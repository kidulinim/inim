# Phase 5 plan — messaging reliability, MVP gate (non-Android)

**Status:** done 2026-12-29, all patches complete (plan: L2, 2026-12-24). Spec v0.12 §13 Phase 5, §6.3, §6.7, §6.8,
§8, §15.1, §15.3; [ADR-021](../adr/ADR-021-i2p-transport-binding.md).
Criteria go into [`p5-test-matrix.md`](p5-test-matrix.md) before each
patch's first CI run; results into [`p5-results.md`](p5-results.md).

Phase 3 built the frames, the outbox (the engine's frozen fanouts), retries
and restarts on a simulated network; Phase 4 put them on the real router.
Phase 5 makes them hold for everyday use: a contact that is away for a week,
a slow network, a group whose members are rarely online together. At its end
stands the MVP gate (§15.3).

## 1. Decisions of 2026-12-24 (owner)

| # | Decision |
|---|---|
| R1 | Phase 5 starts **before the end of Phase 4** (left there: WP4 D10.2 on the stand, WP6). Its patches do not touch the fork or the transport crates while the first expert works on them; the rows that need two real routers close on the stand in patch P5.6. |

## 2. What the research found (2026-12-24, on `a17135d`)

Measured with a probe on the simulated network, optimised build.

| # | Finding | Measured |
|---|---|---|
| R-1 | **Messages were lost for good and said to be delivered.** MLS reads a message as long as at most 99 later ones of its sender were read before it (OpenMLS out-of-order tolerance, 100 in the engine). The link sent the first attempts of newer messages ahead of the retries of older ones; the receiver's engine dropped the older ones as `Stale`, and the node acknowledged them with DELIVERED. | 300 messages written to a contact that was away: **100 arrive, 200 are lost, all 300 are acknowledged as delivered** — with no loss on the network at all. 10 % loss: 100 of 300; 30 % loss and 1.5 s delay: 240 of 300; after a restart of the sender: 100 of 300 |
| R-2 | **The same with changes of the group.** The engine keeps the message keys of 5 past epochs. A member that catches up on more changes by an admin than that, before it gets what a third member wrote earlier, cannot read it any more, and said "delivered". | a third member's 10 messages: with 3 or 5 renames 10 arrive, with 6 or 8 renames **none** |
| R-3 | Behind an own change that waits for an absent contact the engine queues 256 messages; the 257th was refused with the engine's raw text. | 256 of 300 accepted |
| R-4 | A second own change while one is pending is refused (`InvalidTransition`). | — |
| R-5 | The first retry comes after 3 s, whatever the network. Typical I2P round trips are seconds, so most messages would go out two or three times. | 20 texts took 20, 21, 40, 56, 67 datagrams at one-way delays of 0.25, 1, 2, 4, 8 s |
| R-6 | A message the engine queued and refused later (its author was removed meanwhile) vanished: the engine's `QueuedIntentRefused` was not read. | — |
| R-7 | While a message waits behind an own change that an absent contact has not taken, the node wakes **five times a second**, for days if need be (`QUEUE_POLL_MS` = 200): a phone's battery. Found while P5.1 was tested, and fixed in it. | 18 000 wakes an hour; now 70 to 120 |
| R-8 | A contact that does not answer gets everything that waits for it, over and over. | in a day: 1 message 150 datagrams, 20 messages 2 100, 64 or more 5 400 (2.4 MB); 20 messages of 10 kB 3 700 (18 MB) |
| R-9 | Thousands of messages that wait make the node slow: each one written is the dearer the more there are, and once a minute all are read. | 7, 19, 28 ms a message with 1 000, 2 000, 3 000 waiting; also when all arrive: 10 ms at 500 messages of an epoch, 52 ms at 3 000 (the engine reads through an epoch's messages at every step) |
| R-10 | An invitation to somebody who is away fails after three minutes, a founding with one of three away fails for all, and a restart forgets both without a word. | 175 s; 285 s |
| R-11 | A Welcome the invitee cannot join from (its keys are gone) is sent for ever; neither side is told. | 146 errors a day |
| R-12 | A member that lost more than 1 000 messages of one author in a row never reads another one of that epoch (`DEFAULT_MAXIMUM_FORWARD_DISTANCE` of OpenMLS). It happens when they expired while it was away. | 990 lost: the next is read; 1 010: none ever |
| R-13 | A group with nobody else in it (founded alone, or the last member removed): its next change is never confirmed, since nobody can take it, and every later one is refused. | — |
| R-14 | A change the engine had kept in its queue is made twice when the node starts again before somebody took it (latent since Phase 3: the fanout did not name the queue entry). | — |

R-8 … R-14 were found by the research for P5.2, on `30c21ea`.

Smaller gaps: message states are only sent, delivered, invalidated, for the
whole message, not per recipient; no read receipts; `SYNC_REQ`/`SYNC_RESP`
have codes and no body; an own message sent and lost from the timeline by a
crash between the freeze and its row (ADR-007); engine errors at ingest,
Welcomes that can never be joined and a protocol mismatch are counted and not
shown; the limiter of session resets by `HELLO` grows in silence
(p4-results finding 12).

How others do it: RFC 9750 (MLS architecture, §5.2, §6.3, §7) leaves the
tolerance for reordering and the number of past epochs to the application and
asks the transport for reliable delivery; Signal Desktop and WhatsApp
answer a message that does not decrypt with a retry receipt, and its sender
encrypts it again, at most 5 times; Briar's transport keeps the state of
every message at every peer; the streaming library of I2P starts with a
timeout of 9 s and adapts it (RFC 6298).

## 3. Patches

| Patch | What | Register rows |
|---|---|---|
| **P5.1 "Delivered means stored"** — **complete** (CI run 51563252396) | receivers answer truthfully (stored, held, unreadable); what a member could not read is encrypted again; the order window; a message is stored before the engine gets it and waits there if the engine cannot take it; the state of every message at every recipient, with a reason when it failed (R-1, R-2, R-3, R-6) | part of AC-P5-D04 (READ is P5.5's); closes no row |
| **P5.2 outbox** — **complete** (CI run 51668638441) | own changes queued while one is pending (R-4); own messages of a branch that lost sent again by themselves; silent peers probed, not flooded; expiry the user sees, cancel; thousands of messages; engine errors, Welcomes and changes that failed shown (R-8 … R-14) | AC-P5-D03, D05 |
| **P5.2b conversations, events** — **complete** (CI run 51725210865) | a contact that was added again has one conversation, the one before is only read (p6-plan R-7, R-8); the node writes its events with what they report (ADR-015 §10); events of messages name their group | closes no row; Phase 6 builds on it |
| **P5.3 pace** — **complete** (CI run 51812659886) | the wait for an answer from the measured round trip, a window that grows, what was overtaken goes again at once (R-5); one `ACK` for many frames; a limit for resets by `HELLO` that grows; an enrollment goes on at once after a restart; what says how to reach a device goes ahead of all texts | AC-P5-D06, AC-MVP-05 |
| **P5.4 sync** — **complete** (CI run 52363511168) | `SYNC_REQ`/`SYNC_RESP`, the group log (§6.8), catching up from any member; a member removed on a branch it did not follow learns of it (p5-results finding 10); two sides that both went more than 5 changes further while they were apart (P5.2, finding 1) are found and told, and an admin can bring them together | AC-P5-D07 |
| **P5.5 receipts, faults** — **complete** (CI run 52448860439) | read receipts inside MLS; protocol mismatch; damaged state; two clients of one daemon; somebody who was removed uses a new invitation without removing the contact first, if the user says so (found by the first expert on the stand); a datagram for a lane that is not open yet is not handed over, and after a start the `HELLO` does not wait for the proof that the list is published (p5-results, "P5.3", finding 17); a node that is told that the network changed asks everybody it owes something at once (agreed with the first expert); events for a message that waits and one that was withdrawn (asked for by the third) | AC-P5-D04, AC-T-24, AC-T-28 |
| **P5.6 the rest of the MVP gate** — **complete** (CI run 52547555944) | the transit setting (§10); damage and transit on real routers; what is the matter with a conversation is found by who looks later. Phase 4's WP6 showed the rest (audit of 2026-12-25: AC-P5-D01, D08, AC-T-11, 13 … 15, AC-MVP-01 … 04, 06, 07 are complete) | AC-T-12, AC-MVP-08, AC-MVP-10, AC-T-27 but for a phone's conditions; AC-P5-D02 closed with F-14's row HD1 |

The order follows the damage: first nothing is lost or said wrongly, then
nothing gets stuck, then it is fast. A patch that changes this list says so
here.

## 4. P5.1 — design

**What an `ACK` says of a whole group message** (ADR-021 item 3):

| Level | Of a message | Of a commit or proposal |
|---|---|---|
| DELIVERED (1) | stored in the receiver's timeline | its engine has it, whatever comes of it |
| RECEIVED (0), no fragment list | held unopened: something is missing (a commit, the user's consent to a new copy of the group) | held unopened |
| **UNREADABLE (2), new** | will never be read as it was encrypted | (not sent) |

The receiver tells the senders of what it held as soon as the engine has
worked on the group; it does not wait to be asked.

**The sender.** A commit or proposal is accepted (H2) on DELIVERED or on
RECEIVED of the whole frame: either way it is outside this device. For a
message: RECEIVED keeps the frame; every 30 s to 10 min one unit asks about
it. UNREADABLE, or RECEIVED from a peer that is more than 5 epochs further
or for 60 s on this device's very epoch, gives that copy up: the message is
encrypted again, the same Marmot app event (so the same message for everyone
who has it), in the present epoch and for the whole group, because members
that hold different messages could choose different branches (ADR-022). Its
engine refuses when the group has a member the message was not written for
(`only_to_members`). After 5 encryptions for one recipient it has failed
there. A sender that lags more than 5 epochs behind what the peer names does
not encrypt until it caught up; other messages go ahead meanwhile.

**Order window.** Per group and peer no message leaves more than **64** places
ahead of the oldest one the peer has not taken (99 is what MLS reads; the
rest is for places that never left), and a commit does not take the peer
more than 5 epochs past the oldest message it has not got. What it holds
unopened holds up no commit: that may be what it lacks. A frame the
peer passed over 8 times in a row, though it was heard, steps aside. The
units of an older frame go before a newer frame's.

**Before the engine.** An own message is written to `messages` first
(`pending`), then handed to the engine; when the engine cannot take it (its
queue is full, the group is in the middle of something) it waits in order,
over restarts. The same app event again is the same message: nothing
happens. This closes ADR-007's gap.

**Per recipient.** Table `delivery`: waiting, received, again, delivered,
failed with a reason (`unreadable`, `left`, `not_a_member`, `expired`,
`access_revoked`, `superseded`, `new_members`, `engine_refused`).
`Node::deliveries`, event `Delivery`, `Node::send_again`.

**What a dishonest member can do.** Say "delivered" of what it dropped: it
harms itself. Say "unreadable": 5 more encryptions of each message, for the
whole group (bounded, row DL8). Name a high epoch: the same. It cannot hold
up the others: their queues are their own.

**Compatibility.** An older node drops an `ACK` with level 2 as malformed and
would go on retrying; all nodes of a conversation have to be updated
together. INIM is not released.

## 5. P5.2 — design

**One queue per group, of messages and changes.** MLS lets a member have one
change of a group under way, and that one counts when another member has it.
A second one was refused, also "remove Bob". Now each change is a row
(`changes`, migration 0012) before anything else happens, and takes its turn
among the messages in the order the user wrote them, over restarts. A
change is `gathering` (KeyPackages), `queued`, `sent`, `applied`, or `failed`
with a reason; `Node::changes`, `Node::cancel_change`, event `Change`. The
engine's own fanout names the row, so that a crash at any point is made good
without doing the change twice.

**"Remove Bob" holds from the moment it is said.** What is written after it is
encrypted only for the others: the engine gets the list of readers
(`only_to_members`) with every first encryption. If the removal lost to
another branch it is made again there, before the messages. If it fails for
good (I am no admin any more), what was written after it goes to nobody: it
has failed with `not_removed`, and the user decides.

**An invitation waits for the invited.** The KeyPackage is asked for as long as
it takes, by the pace for absent contacts. Of several, those whose
KeyPackages are there are invited a minute after the first; the others get an
invitation of their own when they are heard. A KeyPackage is given out for
one Welcome only: one that a Welcome came for, joined or not, is not given
out again.

**A contact that is away is asked, not flooded.** After 4 attempts without any
sign of it, one unit of the oldest frame and one unit of another, each in its
turn, are all it gets: 10 minutes apart at most, an hour after the first day;
something new makes the node ask at once, if it did not in the last 30 s
(P5.3: 8 s; 1 s for each contact that is away, up to 30 s). When
it is heard, everything leaves in order. A device that gets something it can
do nothing with yet says so (`RECEIVED` with an empty list), so that it is
not taken for one that is away.

**Waiting costs nothing.** While every member this device reaches has its
window of 64 full, a message is not encrypted: it is a row. It can be
withdrawn without a trace, and is encrypted for the group of the day it
leaves. The bytes of frames that wait stay in the engine's record; what is
owed is looked up in the database, not by reading every fanout.

**New keys.** After 500 own messages in an epoch, or 30 days in it, the node
gives its leaf new keys by itself (a self-update): a new epoch, so a gap
never reaches the 1 000 of R-12, and an attacker that once read the keys is
out again. It waits until nothing else is under way.

**A message costs what the first one did.** The engine keeps an own message
as `Sent` for ever, takes that for something that may have to be settled, and
reads through all of the last six epochs at every step. As soon as it is
frozen the host now puts it down as one of another member that was read: it
weighs as much between two branches, and its place in the sender ratchet
stays used.

**A branch that lost.** Its messages go again after 30 s, for those they were
written for, behind what the engine makes again of the changes. Who had
them has them back; the same Marmot event, so nobody has them twice.

**Withdrawing.** `Node::cancel_message` says what it could do: `gone` (it never
left: it is forgotten), or who may have it and who has it. That a unit is
about to leave is noted before it does, so the answer is true after a crash
too. `Node::cancel_change`: until it is made.

Members choose between two branches of a group by the messages on them, too
(ADR-022): a message that some have and others never get can keep the group
split for good. So whoever is not to get a message that has left gets another
one of the same author and epoch: one that is on its way anyway, or an empty
one (`inim.blank.v1`), sent then. If the group has moved on to another epoch
and there is none, the message cannot be withdrawn (`already_sent`).

**A second look.** A member that comes back after several changes and finds
two branches weighs them all at once, and the engine then counts messages of
the past they have in common for the shorter one alone (p5-results, finding
13): it went another way than everybody else, and stayed there until the next
change of the group. When a branch the engine has parked goes further than
the one it is on, the host has it weigh them once more, from where it is now.

**What cannot work is said.** A Welcome that cannot be joined is answered
`UNREADABLE`; the inviter removes the member and invites it anew, once, by
itself, and tells the user (`WelcomeFailed`; there: `WelcomeUnusable`). A
message the engine fails at three times is answered by what its record says.
`EngineTrouble`, `GroupEnded`, `GroupReturned`. A commit nobody is owed counts
at once (R-13). A commit stays owed to everybody who is still a member, also
after 14 days: without it the member cannot go on.

**The router's netdb.** At most 8 actions are under way at a time, as many as
the router takes; the reading of my own request box goes first. When nobody
could be asked, because the router has no tunnels yet, and somebody waits at
the screen, the request box is tried again after 30 s and not after 5 min
(proposed by the first expert, p4-box-transport.md §5).

**Not here.** What to show and when to notify is the client's. Priorities
between groups: P5.3, with the pace.

## 6. P5.2b — design

Asked for by the third expert's research for Phase 6 (p6-plan §5) and written
before P5.3, because P6.2 builds on it.

**A contact has one conversation.** ADR-005 (patch D10, note 5) and
specification §6.5 say that a contact that is added again gets a new
conversation and the one so far is only read from then on. The node made the
new one and left the old one as it was: both carried texts, and nothing told
them apart but the members. Now the group an enrollment makes is noted with
it (`conversation`, migration 0014), and the conversation so far is closed in
the transaction that begins what replaces it: with the old access when I
agree to a contact that asks again; with the new contact otherwise, at either
side. So there is never a moment with two.

- `Node::conversation_with(npub)` names it. `None` between the yes and the
  new group. It is stored, not guessed: a group of three that one left has
  two members as well, and is no conversation. A conversation that others
  were invited to is a group like any other; it is not closed.
- **Closed means:** nothing of mine leaves in it, not even a card, a key or a
  profile; what the other says there about its keys and its addresses counts
  for nothing (`Refused("conversation_closed")`). What waited there has
  failed, with that reason, and is told: the user meant that person, and who
  asks to be added again may be somebody else. What the other wrote before it
  knew is stored if it still comes. It can be read as long as the user keeps
  it.
- A crash between the closing and the rest is made good at the start, before
  anything leaves.
- A contact that was added again before this patch keeps its former
  conversation unmarked; `conversation_with` names the right one all the same
  (`group_before`). Nobody but the tests has such a profile yet.

**Events are kept with what they report.** Until now the node told its events
to whoever drove it, from memory: a crash between a message and its event lost
the event. `NodeOptions::event_row` is a function that turns an event into a
row (type, conversation, JSON; the form is `inimd`'s), and the node writes the
row into `events` (migration 0014):

| Events | Written |
|---|---|
| `Message`, `Delivery`, `MessageInvalidated`, `MessageRestored`, `NotDelivered` | in the transaction of the message or of what became of it: after any crash the last event about a message says what the database says |
| all others | right after their state |

`Node::take_numbered_events` gives each event with its number; numbers only
grow, also after rows were deleted. `inimd` may add rows of its own and delete
old ones. A request that is refused leaves no event (AC-T-30). Without the
function nothing is kept and nothing costs.

An event about a message names its group and its `app_event_id`. INIM's own
payloads (cards, keys, profiles) are no `Message` any more.

**Not here:** the table is written when P6.2b gives the function, and until
then nothing is; `resolve` of `inimd` asks `conversation_with` from P6.2 on
(p6-plan §5); pages of messages by place are for P6.4.

## 7. P5.3 — design

Until now the first retry left after 3 s, whatever the way, the wait doubled
with each, and 8 units were under way at most, which counted as lost after 3 s.
On a way of 3 s and more nearly everything went out two to four times; on one
that loses datagrams a single lost message held up the 64 behind it for
minutes. The research is in [p5-results.md](p5-results.md), "P5.3".

**What is measured** (`src/pace.rs`, one for each contact, in memory): the
time from a unit that left once to the `ACK` made for it (RFC 6298: the
smoothed round trip `s` and its spread `v`). A unit that left more often says
nothing, because it is not known which one was answered (Karn), but for two
cases. An answer that comes sooner than any can is that to the unit before, if
the unit left again because its wait was over (and not because the peer was
back). And when a **second** answer to the same frame arrives, the peer got it
twice: it had not been lost, the wait was too short. Which two units these
were is seen from the time between the answers: two of the times the frame
left are as far apart (the waits double, so mostly only one pair is). If none
are, nothing is measured. Without this a link whose way became several times
as long would send everything twice or more for ever; and were the first unit
always taken for the one answered, a contact back from 40 s of absence would
seem to be 40 s away, and the next text that is lost would wait that long
(found by row HD2 of F-14).

| | Value |
|---|---|
| Wait for an answer | nothing measured: 3 s, ×2 with each attempt, ± 20 %, as before; the first wait 6 s once an answer came only after the second attempt. Then `s + max(v, s/4)`, 1 s to 60 s, plus 0 to 25 % by chance; twice that after the second attempt in a row that the peer says nothing after, and so on |
| A unit that left before one that was answered | `max(s, last) + max(s/8, v)`: it was overtaken, so it is likely lost (RFC 9002 §6.1.2). Of a fragmented frame only that fragment goes again |
| Units under way | 12 to begin with, one more for each that is answered while the window is full, 64 at most; one more in a round trip once it was cut |
| Cut | half, at least 12, at most once in a round trip, and only if the round trip has more than doubled against the shortest of the last one to two minutes: on I2P datagrams are lost without a queue |
| Forgotten | with a new session; when a contact comes back that was not heard for three minutes |

RFC 6298 waits for four times the spread. Here a retry that comes too early
costs one datagram, and one that comes too late costs the reader the wait; in
the model the short wait costs 0.02 datagrams a message more and brings a lost
message a third sooner.

**A peer that does not answer.** One that was there just now is asked at least
every 15 s for two and a half minutes: a tunnel that broke is replaced within
one. After 4 attempts without a word it is taken to be away as before
(P5.2), now after four waits, not after 45 s. For the first hour it is asked
at least once a minute: a phone goes from one network to another, a laptop is
opened again, and neither node learns that the way is back. Before, and with
the waits doubling as they did, a text written during five minutes without a
network came up to eight minutes after its return. Many that are away together
are asked no more often than one in 4 s, and one not heard since this node's
start as before (row B5). One retry of the oldest frame no
longer holds up all the others, if the peer was heard since the one before.
A frame that is not answered while the peer answers others: the wait doubles
from the 8th attempt on. An answer "I have nothing of it yet" is no reason to
ask often: 3 s, ×2.

**Nothing is given up sooner.** What gave up after a number of attempts (a
`KP_FETCH`, a relay, a refusal of an enrollment, a `HELLO`, the order window
that lets one pass) now needs the attempts **and** the time they took at the
old pace: 3 s · (2ⁿ − 1), less the 20 %.

**One `ACK` for all there is to say** (`src/answers.rs`). The first answer
after a quiet time leaves at once, so a talk is as fast as before; others wait
until 200 ms after the last `ACK` to that contact. The newest comes first, the
round trip is measured by it. An `ACK` with fewer than 16 entries says again
what was said `DELIVERED` in the last two minutes: `ACK`s are not acknowledged,
and one that is lost costs nothing if another follows. Entries that were given
at different epochs leave in `ACK`s of their own, because the diagnostic is one
for a whole `ACK`. The format is unchanged, an older node reads it.

**What the way itself needs goes first.** After a contact's client key was
replaced, or an address changed, the other side cannot answer until it has the
message that says so (`rotate`, `card_update`). Such a message is no longer a
text among texts: it stands in no queue, leaves before everything else, is the
one a peer taken to be away is asked with, goes along with every other question
to it, and has 16 places past the order window. Before, a device that started
again with the new key in use and not yet published wrote its texts, heard
nothing, took the contact to be away and left the message that would have ended
the silence behind the texts: 11 to 18 minutes (found by the first expert, who
wrote the row RT6).

**`HELLO`.** The time between two resets for one contact is 5 s, and doubles
while they follow each other, to 5 min; after an hour without one it is 5 s
again (p4-results D3, findings 9 and 12). And the two ends of an enrollment under way say
`HELLO` to each other as contacts do, when the Destination of one opened: the
other's router may hold the session of before, and the yes or its `ACK` went
there for two to four minutes (the first expert's finding with WP6). At an
enrollment or link Destination a `HELLO` counts only from somebody whose request
is under way there; nobody else gets a word (ADR-005). Who waits for a decision
is not told that this device started: the `HELLO` goes out just ahead of the
answer.

**A young enrollment** has somebody looking at the screen. Its frames are
repeated at least once a minute for half an hour, then as seldom as everything
else. Before, the wait had grown to 6.4 minutes after nine attempts, and on the
real network a request that had been lost for a while was there after 14 minutes
(RN8; why it was lost is the first expert's question).

**Left as it was:** the first unit to a contact without a session, one at a
time, 250 ms apart; the order window for messages; the kinds of datagram; how
often a peer that is away is asked.

**The real network.** The first run of the job `real-net` (WP6b, `99a5009`)
measured texts one way: half within 0.5 to 0.6 s, nine in ten within 0.8 to
1.5 s, the longest 21 s. So a round trip takes about a second, and the 3 s to
begin with are enough for nearly all and not much too long. The model of the way
that the window was chosen by is ours (`src/link_model.rs`); losses and a long
catch-up on the real network have not been measured yet.

## 8. P5.4 — design

What a member of a group missed came from its author alone. An author who was
gone, for a night or for good, left everybody who had not been there at that
moment without it; and behind a missing change waited everything after it,
whoever wrote that.

**The frame is good from anybody.** An `EVENT` of a group is wrapped with a key
of its epoch, signed inside by MLS, and named by the hash of its bytes; nothing
in it says who sent it. The offers of patch C2 are relayed that way since
Phase 4. So nothing new travels: the frame that comes from another member is
the one the author made, the receiver treats it as such, and answers the author
as before when that one comes too.

**The group log** (migration 0017, table `group_log`; `src/db/sync.rs`). In a
group of three or more each member keeps what went through it. With each frame
goes the epoch and the *state* it was made in: the 8 bytes an `ACK` names since
Phase 3, now taken from the very key the frame was opened with. That names the
branch as well: two branches have an epoch 7 each, but not the same state 7. A
frame that was not opened is known, and not passed on.

**To compare** (`src/node/sync.rs`). Only the last five epochs matter: what is
older the asker can neither read nor go back for (`PAST_EPOCHS`, ADR-022). So
the question holds a fingerprint of the ids of each of these epochs, which
makes it 100 to 200 bytes however old the group is, and the answer names the
ids of the epochs that differ. An epoch of more than 256 messages goes in
sixteenths. This is what makes one round enough where a general protocol for
the difference of two sets needs several, each of which costs seconds here
([ADR-006](../adr/ADR-006-group-mesh-gossip.md) "Why not otherwise").

**To take.** 64 frames at a time, and never in an order in which a message
becomes unreadable: messages of an epoch before its changes, and no change
while a message made more than four epochs before it is lacking. Then both
compare again. A member thirty changes behind goes in six or seven steps.

**What comes by itself has to wait for it.** A member that comes back gets the
changes from whoever made them within seconds, as before. If there are more
than five, the messages of somebody who is gone are unreadable before anybody
could be asked for them. That is the ordinary case, not the odd one: a group
in which people are added while one member is on holiday. So there is a door
(`sync_door`): a change is not opened as long as it is not known that nothing
older than five epochs is lacking. It is shut where a frame is opened, in the
host's peeler: whatever way a change comes, from its author, from another
member, or from what the engine had put aside, it passes there, and the engine
needs no patch. For the engine such a change is one it cannot read yet, which
it keeps and which is handed to it again. Whoever brought the change is further
on, and is asked at once.

**Who asks whom, when.** Only the one who lacks something can say what; so
nobody sends unasked. But it does not know that it lacks something. Whoever
gets something new compares with others one to two minutes later, by turns;
who sees in such a question that the asker has something else asks in turn.
After a start the first member who is heard is asked, half a minute later: what
the others owe it is there by then.

**What must not happen.** (1) *Nothing ends*: the log of one is pruned an hour
before that of another, which then seems to have something the first one lacks,
gives it back, and is given it back in turn. So the bytes go after 14 days and
the id stays as long as its epoch can be asked about. (2) *Everybody sends at
once*: a member back after a week gets its messages from one, not from ten. (3)
*A liar holds others up*: who names ids and does not send them is left after 90
seconds, and the next one is asked.

**Whoever was removed** gets what was made before its removal took effect. Its
copy takes the removal like any change. Only if it had made or followed a
change of its own at that epoch does the engine weigh the two, and it cannot
see from outside that everybody went on behind the other one. Then the others'
word is told to the user, and what it writes to them fails at once
(`not_a_member`) and does not hang (P5.1, finding 10).

**Copies that do not come together** (P5.2, finding 1). MDK goes back 5 changes
and no more, by its protocol; raising that would mean keys kept for longer and
another protocol than Marmot's. When both sides went further than that, or a
copy began behind the point where they parted, they stay apart. Until now both
said `Ok`. Each answer names the states the answerer went through, so both find
the last one they shared, and count. That is certain, not a guess after some
time: row SY3 lets sides part by 4 to 9 changes, and exactly those that never
meet are told. MDK's rule for the way back is that a usable copy is
replaced by its user's consent only, whatever epoch or rank the other branch
has. So an admin on the side that leads removes the member and invites it anew
(`Node::bring_back`; both sides doing so would change places, so the other side
is refused), its user takes the offer, and what it wrote since is sent again.
A member that is on the way of the others, but lacks a change that none of
those it reaches has any more, is told that it is *behind* only when whoever is
away has had a day to come.

**What it does not do.** It asks nobody in a conversation of two: there is
nobody to ask. It gives a new member nothing from before its time: it has no
keys for it. A member can be made to believe a comparison by somebody who lies
in it; it then lacks what it lacked before, until it asks the next one.

## 9. P5.5 — design

Two halves: what the user is told and can say (**a**), and what happens when
something is broken (**b**). Measured or read on `353ee1e2`.

| # | Finding | |
|---|---|---|
| R-15 | **A damaged database of the engine is not noticed.** `inimd` checks its own on every start (§9.2); the engine's, which holds the MLS state, nobody does. One page of 40 spoiled at a time: in 33 of 41 cases the node opened and sent; an error in the middle of a step was counted, and it went on | measured |
| R-16 | **A group whose state cannot be read is silent.** The engine puts it aside at the start. The user is told nothing, a text there is refused as "unknown group", what the others write stays `received` for ever | measured |
| R-17 | A frame of another version, and a `HELLO` that does not name ours, are counted and nobody is told. A newer invitation is called invalid | read |
| R-18 | Two nodes on one profile are kept apart by `inimd`'s lock alone; a program that has the node inside it (Phase 7) could open it twice | read |
| R-19 | With no router the frame layer hands its datagrams to a transport that drops them: a text is `sent` though it never left this machine, taking it back says "somebody may have it", and after 45 s the contact is taken to be away | read; the third expert |
| R-20 | After a start the others go on writing to the Destination of before until my `HELLO` makes them stop, and that waits until the router has read my list back from a floodfill: 36 s of 61 | measured with P5.3 |

### a. Said and heard

**Read.** `READ` travels inside MLS (§8.2), and it goes **to the author alone**:
in the conversation of the two, also for a message of a group. Said in the
group itself it would go to everybody: nine times the datagrams of the message
in a group of ten, one more message of an epoch at each member, and all would
see who has read what. Whoever has no conversation with the author says
nothing. The payload `inim.read.v1` names a group, unless it is this
conversation, and the first eight bytes of the ids of up to 256 messages. It
names them one by one: "all up to this one" would count one that never arrived.

- **Off until the user says otherwise**, for all or for one contact. It tells
  when somebody looks at the screen, and with a public link contacts are
  strangers. Signal and WhatsApp have it on; Threema can be told for each
  contact; White Noise has none.
- **Both or neither**: what a contact says is kept only while I tell it too.
- **What was read while it was off is not told later.**
- **One on its way at a time.** Until the author has it, what is read meanwhile
  collects, and goes with the next one. So somebody who scrolls through three
  hundred messages sends a handful, and to one that is away one waits, however
  much is read. No timer.
- How far the user has read is kept for each group (`read_to`), by the place
  the messages came in: whatever arrives later is unread, also if it was
  written before. All programs of one daemon share it.
- A receipt is a message like any other underneath, so nothing is lost with a
  crash. It is no event, and its rows go after 56 days.

**A text of one's own that waits, or is taken back,** is an event now:
`MessageQueued` in the transaction that stores it, `MessageWithdrawn` (with
`gone`) in the one that ends it. A text that is refused at once leaves neither.
Asked for by the third expert (ADR-015 §10). **What was begun is finished:**
taking a text back has several steps in two databases; that it was begun, and
whether anything had left then, is noted first (`withdrawing`), and a node that
died in the middle does the rest when it starts. Before, such a text stayed in
the list as failed, and nobody was told.

**Somebody who removed me gives me a new invitation.** Until now
`already_contact`: remove him first, then use it. Now I can say *again*, with an
invitation, a link or a search. **Nothing changes until he says yes**: my
contact and our conversation stay as they are; his yes replaces them, in the
order of ADR-005 (patch D10, note 5): the old access is revoked, the
conversation so far closed, the new one begins. If he refuses, or nobody
answers, or the invitation was an old one that somebody else passed on, I have
lost nothing. Without the word it is refused as before: whoever holds a stolen
`nsec` makes invitations too. If he asks me again meanwhile, that is no question
any more. The word is kept with the request (`invite_in.again`,
`box_search.again`) and is used up by the contact it makes. It has calls of its
own (`use_invitation_again`, `search_again`; in the API the parameter `again`,
which an agent cannot use: it would give away its owner's conversation).

**Another network** (`Node::network_changed`, for the command of
[network-changed.md](network-changed.md) §3). Destinations and sessions stay,
the way does not: what was measured is forgotten, and everybody something waits
for is asked at once and then as at the beginning (6 s later, ×2), whoever is taken
to be away with one unit as always. Nobody else hears a word: a lane that has nothing to
send keeps its quiet (§3a there). How long somebody has been away is not
forgotten: with it a hundred contacts that have been gone for more than a day
would have cost six times the datagrams for an hour.

**A lane that is not open.** The transport says when a Destination is ready
(E5). Until then nothing is handed over for it: no attempt is counted, the text
is `queued`, and taken back it is gone. When it opens everything leaves at once.

**`HELLO` when the lane opens** and not when its list has been read back. The
list is on its way to the floodfills by then (fork patch `0034`: 3 to 4 s after a
start). The contact's router forgets the session and the list of before and
looks for the new one. If the floodfill it asks does not have it yet, the answer
goes nowhere; so whoever has not been heard when the list is verified gets
another `HELLO`, as before, five seconds after the first at the earliest
(`HELLO_RESET_MIN_MS`). An inviter that has not got my request yet is told
nothing at the opening: a `HELLO` of somebody it does not know means nothing.

### b. Broken

**Another protocol** (AC-T-28). A frame says its version first. The one frame
that stays the same for ever is `HELLO`: always of version 1, always with the
versions its sender speaks (QUIC keeps its version negotiation apart from its
versions in the same way, RFC 8999). Then:

- a frame of another version is not looked at. Its sender gets my `HELLO`, once
  an hour at most;
- a `HELLO` without a version I speak, or with a feature I do not know whose
  name ends in `!`, and a payload (card, key, offer) of a later version: we do
  not understand each other;
- `ProtocolMismatch` names the contact and what it speaks, once, until
  something of it is understood again. Nothing is tried in another version:
  there is no way back to an older one, only the ones a node speaks;
- a payload of a later version is kept apart from a frame of one: a contact
  whose frames I understand can still send a card I do not. What was there
  before it stays in force;
- an invitation or a link of a later version is refused as `protocol_mismatch`,
  and a request whose answer is of one ends with that reason. A stranger who
  asks at my link in a later version gets no word, as before.

**A damaged database** (AC-T-12). Both are checked before anything is read, page
by page and as a whole: 10 ms a megabyte. The node does not open on a damaged
one (`NodeError::Damaged`). An error of a database while the node runs makes it
look at both files, once in ten minutes at most: whole, it goes on (a full disk
is no damage); damaged, it stops for good, and nothing leaves it any more.
`inimd` says `failed` and which of the two is damaged, in `info`, as an event
and to every call.

**One group that cannot be read** is `GroupStatus::Damaged`, told once a start
(`GroupDamaged`). Nothing is sent there, everything else goes on. It is replaced
like any copy that is lost: invited again, or the contact added again. The
engine takes no Welcome for a group it holds rows of; so what is left of the
damaged copy is deleted from its storage when the Welcome comes, not before.

**One profile, one node** (AC-T-24). `Node::open` holds a lock beside the
engine's database; a second one is refused (`profile_in_use`). Clients of one
`inimd` cannot collide, since one thread owns the node; a test with a dozen of
them at once, and a kill in the middle, says so.

**A text to a group that is none** was stored and waited for ever; it is refused
now before anything is stored. (Found with DS4.)

**Not here.** That both databases are of one moment (a copy of one restored
without the other) is for Phase 11 with the backup (AC-T-29).

## 10. P5.6 — design

What the MVP gate still lacked on `449807b8`:

| # | Finding | |
|---|---|---|
| R-21 | **Transit cannot be set.** The router can do it (F-6, stand mode `tr1`); `inimd` writes the platform's default into `i2pd.conf`, and there is no method, no command, nothing kept | read |
| R-22 | **The state of a conversation is told once.** `forked` and `damaged` come as an event and with the refusal of a text; who looks later finds them nowhere | read |
| R-23 | **What a contact's card said of its version is forgotten with the next start.** Of frames the next one says it again; a card may come once in years | measured (GF4) |
| R-24 | **A profile whose own database is damaged stays locked and does not say why.** `inimd` writes it to its log; `info` and every command say `locked` | measured |
| R-25 | **A database that is damaged while the node runs is not noticed.** The node stops at the first error of a database (P5.5), and there need not be one: what it uses lies in SQLite's memory. On the stand it went on for as long as the row looked, and acknowledged 43 texts | measured (GF2) |

### a. The transit setting

- `enabled`, `share_percent` 0 … 100, `max_tunnels` 2 … 100 000 (spec §7.7; the
  router takes 1 over its control channel, but makes 2 of it when it starts with
  it). Until somebody says something: the platform's default, as before.
- **Outside the encrypted database**, in `<profile>/transit.cbor` (0600; written
  to a new file, synced, renamed; with a sum over it). The router starts before
  the profile is unlocked: out of the database it would relay by the default
  until somebody unlocks, against what the user said. It is no secret: the
  router's own RouterInfo shows it.
- **A file that is there and cannot be read means off**, and `info` says so. What
  the user chose is not known then, and relaying other people's traffic is the
  choice that cannot be taken back.
- **Kept first, then the router is told**, over the control channel, without a
  restart. The answer says how far it got: `router_confirmed` (the router has
  read it back so), or `saved` (none is ready, or it does not answer within
  4 s; the ones after it are then answered at once until it does).
- **A router is ready only once it has it so.** Its configuration is written of
  the same setting; when it answers for the first time it is asked, and told if
  it says otherwise. Only the supervisor's task speaks to it about this, and
  settings are taken one after the other, so four clients at once cannot leave
  file and router apart (GT3). It is asked every 30 s as before: if another
  program has changed it, it is told again.
- Running tunnels of others are not cut (F-6): they end within 11 minutes, and
  the answer says how many there are.
- The owner's alone (`transit.get`, `transit.set`) until P6.7, which has spec
  §10.3's right for agents, `transit.configure` ([ADR-015](../adr/ADR-015-agent-api.md)
  §4). A hidden router refuses `enabled` (`router_hidden`); the rest is kept for
  when it is none.
- **What the user is told at the switch** (closes the [TV] of spec §7.7): with
  transit off, or a share of 0, the router's public record carries the mark `G`.
  The routers it connects to see it at once; in the network database it is there
  with the next regular publishing, up to 39 minutes later.
- Phase 7: the conditions of a phone (unmetered, charging), the switch in the app.

### b. Who looks later

- `contacts.list` has `conversation_state` beside `conversation`: `ok`,
  `recovering`, `forked`, `damaged`; null while there is none, and to an agent
  that may not see the conversation. (The engine of today never shows
  `recovering`; the word is there for the one that does.)
- What a payload of a contact said of its version is kept (`settings`) until one
  of it is read, the contact is removed, or this node is another build, which may
  know more.
- A profile that does not open says why: `info` has `unlock.failed` (a code and a
  sentence that names the file), and whatever is refused with `locked` says it
  too. There is no event: the log is in the database that does not open.

- **A running node looks at its files by itself**, without a reason: 10 s after
  the last look for each megabyte of both files, at least 30 s and at most a day.
  A look takes about 10 ms a megabyte, so it costs a thousandth of the time. The
  size counts and not how long the last look took: else a slow machine, or a busy
  one, notices later (p5-results, "P5.6", finding 12). Only where a look takes ten
  times as long as that is it put off, so that it costs a hundredth of the time at
  most (the quickest of three, for one that had to wait for the disk says
  nothing). The node is never woken for it: one that sleeps writes nothing either. Damaged, it
  stops as before. The node waits while it looks, so with a database of a gigabyte
  10 s in three hours: before anybody has one, this look goes to a thread of its
  own (the first expert's decision). A look after an error stays where it is.

### c. On real routers

Part `gate` of `p4-stand.sh`: rows GT8, GT9 (transit at Alice's router) and
GF1 … GF3 (damage at Bob), side by side, since the tunnels of others take ten
minutes to end.

### d. AC-MVP-08: every failure, one by one

Closed: nothing leaves, nothing is taken for good. Visible: told by an event or
an answer, and found by who looks later.

| Failure | Closed | Visible |
|---|---|---|
| the contact's LeaseSet has another key than its card | TS7 | TS7 (`peer_key_mismatch`) |
| a stranger, or one without a right, at a lane | TS2, TS3 | to the owner as a count |
| a contact is revoked; the router has not confirmed it yet | TS12, TS13, WE10 | WE10 (`router_confirmed` or not) |
| two copies that will not come together (`FORKED`), a split | V11, V12, SY3 | the same, and GF4 |
| a contact of another version, or with a feature it cannot do without | PM1 … PM4 | PM1, PM4, GF4 |
| a damaged database, or one damaged conversation | DS1 … DS4, DS7, GF1 … GF3 | DS6, DS7, GF1, GF3, GF4 |
| the router dies, hangs, or somebody else has its socket | RD4, RD5, RD8, WE7 | `info.transport` |
| a second node on the profile | DS5 | DS5 (`profile_in_use`) |
| an agent without the right | AG2 … AG8 | `permission_denied`, the audit log |
| the transit setting cannot be read | GT5 | GT5 |

## 11. Risks

| Risk | Handling |
|---|---|
| Encrypting again wears the ratchet and doubles traffic in a large group | bounded per recipient; only messages older than 5 epochs, or lost out of order, which the window prevents |
| A held message is never read (the missing commit never comes) | the state says `received`, not `delivered`; after 14 days `expired`; the change is fetched from any member that has it (P5.4) |
| A member asks the others over and over | nothing is sent that it did not ask for, it acknowledges each frame, 60 questions a minute at most |
| The log doubles what a group takes on the disk | 14 days, 5 000 messages, 64 MiB of a group; none for a conversation of two |
| A split is told that is none | it is counted, not guessed; a copy that could go over and does not is told only after five minutes of the same, counted from when it has all it needs for that, or after half an hour and more if it does not get it |
| New keys while two members change the group at once | the self-update waits until no other change is under way; one that is refused is not tried again for a day |
| A contact that is there and whose answers are lost is taken to be away | it is asked with two units at a time; the first answer that arrives ends it |
| The window slows a contact that catches up | 64 messages in flight; P5.3 set the pace |
| A contact answers to frames it did not get, or never, to change this device's pace | it changes only the way to itself: 1 s to 60 s between attempts, 64 units |
| The short wait sends more than a slow tunnel carries | a second answer lengthens the wait at once; a queue on the way halves the window |
| A receipt says when somebody looks at the screen | off until the user says otherwise, for each contact apart; to the author alone |
| Whoever stole an `nsec` gives an invitation in that person's name | *again* is the user's word, never an agent's; nothing is replaced before the other says yes; the safety number is another one, and a comparison belongs to the enrollment (ADR-005, D10 note 5) |
| A contact pretends to be of a later version | it is shown as such, and costs one `HELLO` an hour; nothing is tried in another version |
| Reading both files at every start takes time | 10 ms a megabyte; a call to a node that has failed tries to open it again, as before, and reads them again |
| The transit setting is readable without the passphrase | it is public in the router's own RouterInfo; it says nothing about anybody the user writes to |
| Whoever may write in the profile's directory switches transit | such a program can change the router's configuration and the program itself as well |
| Looking at the files holds up a node with a large database | a second for 100 MB, once in 17 minutes; ten for a gigabyte, once in three hours |

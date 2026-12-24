# Phase 5 plan — messaging reliability, MVP gate (non-Android)

**Status:** plan (L2, 2026-12-24). Spec v0.12 §13 Phase 5, §6.3, §6.7, §6.8,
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
| P5.2 outbox | own changes queued while one is pending (R-4); own messages of a branch that lost sent again by themselves; silent peers probed, not flooded; expiry the user sees, cancel; thousands of messages; engine errors, Welcomes and changes that failed shown | AC-P5-D03, D05 |
| P5.3 pace | timeout from the measured round trip (RFC 6298), start value for I2P, window, early retransmit; the reset limiter (R-5) | AC-P5-D06 |
| P5.4 sync | `SYNC_REQ`/`SYNC_RESP`, the group log (§6.8), catching up from any member; a member removed on a branch it did not follow learns of it (p5-results finding 10) | AC-P5-D07 |
| P5.5 receipts, faults | read receipts inside MLS; protocol mismatch; damaged state; two clients of one daemon | AC-P5-D04, AC-T-24, AC-T-28 |
| P5.6 on the stand | two real routers: rows of §15.1 for Phase 5, the MVP gate | AC-P5-D01, D02, D08, AC-T-11 … 15, AC-MVP-01 … 08, 10 |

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

## 5. Risks

| Risk | Handling |
|---|---|
| Encrypting again wears the ratchet and doubles traffic in a large group | bounded per recipient; only messages older than 5 epochs, or lost out of order, which the window prevents |
| A held message is never read (the missing commit never comes) | the state says `received`, not `delivered`; after 14 days `expired`; P5.4 lets it be fetched from anyone |
| The window slows a contact that catches up | 64 messages in flight; P5.3 sets the pace |

# E-13 — The node's part of the streams: keys

L3 (second expert), 2026-12-29; rules K1 and K2 as amended by L1 the same day. Spec v0.13
§7.10 (A10, A11, E12), §7.11 "Keys", [ADR-026](../adr/ADR-026-streams.md) decision 3; the
plane itself is in [e13-plan.md](e13-plan.md). The criteria in §4 were written before the
code.

A stream needs a key of each side for the other one, sent inside MLS. That is all the node
has to do with streams, and it is less simple than it looks: a copy of a profile can come
back from a backup, a message can be late, a clock can be wrong, and then the two hold
keys that do not fit. Whether they find together again was worked out on a model first.

## 1. What was read

| Where | What it does | Taken from it |
|---|---|---|
| Briar, Transport Key Agreement Client (briar-spec, `clients/`) | gives old contacts keys for a transport added later | each side sends its key by itself when it can, and asks nobody whether the other one can; a key for a transport not there yet is kept until it is |
| OSPF, RFC 2328 §13.4 | a router that started anew meets a message of its own from before, with a higher number | it goes one past that number: our `h` |
| Matrix, MSC1719 (broken Olm sessions) | a new session when a message cannot be read | at most one an hour for a device: our limit |
| Lightning, BOLT 2 `channel_reestablish` | both say which numbers they hold, so that whoever lost data learns of it | there the claim has to be proved, for money hangs on it. Here a lie costs the liar his own streams and nothing else |
| Cremers and others, ePrint 2024/1886 | who tolerates the loss of state cannot keep a stolen copy out for ever | a number higher than any this profile has given can also mean that somebody else runs a copy of it. It is counted (AC-T-29) |

## 2. The model

Two nodes, all that can happen to them in every order: messages and acknowledgements late
and in any order, attempts to connect, hours that pass, a copy that comes back, with what
was on its way or without it, a clock that is behind. Every state is visited, and from every
one it is asked whether what follows without further mishaps **ends**, and whether it ends
**well**: each holds the key the other one uses.

| Rules | Copies that come back, clocks | States | Bad ends | Without end |
|---|---|---|---|---|
| §7.11 of 2026-12-28 to the letter | 1, behind | 63 818 | **6** | **4** |
| those of §3 | 1, behind | 147 941 | 0 | 0 |
| those of §3 | 2, behind | 10 167 125 | 0 | 0 |
| those of §3 | 3, right (an earlier form of the model) | 5 092 504 | 0 | 0 |
| those of §3, but my key said once each time the lane opens instead of rule 1 | 1, behind | 2 529 235 | 0 | 0 |
| the same | 2, right | 500 527 | **4** | 0 |

And with time, 2 000 runs a row (messages take 1 to 60 s, one in ten up to ten minutes; somebody
tries to open a stream every five minutes):

| | §7.11 of 2026-12-28 | §3 |
|---|---|---|
| Messages when two meet, mean / most | 2.51 / 3 | 2.15 / 3 |
| A copy with an older key comes back: until streams work again, median / 90 % | 3 785 / 3 924 s | **233 / 499 s** |
| Both copies are old | 3 813 / 4 078 s | 251 / 539 s |
| The copy is from before the contact's key came | **never** | 99 / 404 s |

What was found:

| | Fault of the rules | Now |
|---|---|---|
| K1 | The key went out when a `HELLO` named `streams`. After an enrollment there is no `HELLO`: both lanes are open. And whoever was heard since a lane opened gets none, so the busiest contacts would have waited longest | each says its key by itself, to a contact that is there (L1: not to those who are away, and not in a group) |
| K2 | A copy from before the contact's key came has told its own and holds none. It cannot connect, so it is not refused, so nobody says anything again | whoever holds no key of the contact says its own again (L1: the old copy itself begins, not the side that is whole) |
| K3 | "An older or repeated number changes nothing": a copy from before its first key, with the clock behind, can give the same number to another key. Refused for ever, with a message an hour | the same number with another key: the later one counts |
| K4 | One limit for keys said again and new ones: the old copy says its old key, is told `h`, and may not make a new one for an hour | a limit of an hour for each of the two |
| K5 | Both send at once and each sees `h` = 0: both said it again | nothing is said again while it is on its way, or in the minute after it was delivered |
| K6 | "I hold yours" took back what waited for the end of the hour. An older message with these words can arrive after the newer one that asked for the key, and then nobody says anything again (found with the rule proposed by L1) | nothing takes it back; it costs one message now and then |

**Once each time the lane opens** (L1's proposal for K1 and K2) finds together after one copy,
but not always after two in a row: one side has asked and has used up its once, and the other
one comes back from before it was asked. On a server nobody opens the lane again for months.
Hence the growing gaps of rule 1, which need no opening and are fewer messages on a phone
that is opened all day.

Two more rules were tried and left out, for they changed nothing in either table: to answer a
number lower than the one held, and to wait after a change before a refusal counts.

The search is a test (`nk1_every_state`) and runs the node's own rules
(`crates/inim-node/src/stream_keys.rs`), not a copy of them.

## 3. The rules

For each contact, and for each member of a group whom an accepted offer gave access:

1. **Said by itself, to who is there.** As long as I hold no key of a contact, or mine never
   arrived there, I say mine when the contact is heard on the lane: at once, after 1, 2, 4, 8 and
   16 hours, then once a day. Nobody who is away has one waiting, and the node is not woken for it.
2. **In the conversation of the two.** In a group everybody would get it, so nobody says it there
   by itself: whoever wants a stream does (`Node::want_stream`), and the one it is for (`to`)
   answers. Wanting one with a contact whose last `HELLO` did not name `streams` is refused
   (`no_streams_there`), so nobody waits for what cannot come.
3. **Not to who cannot.** Whose last `HELLO` did not name `streams` gets none until one does, or
   until its key comes. One that names it brings a key I still wait for forward, to an hour after the
   last time.
4. **`s` higher than what I hold, or the same with another key:** it counts from now on, and closes the
   connections with the old one. The same number with the same key changes nothing.
5. **`h` higher than my number:** my copy is an old one. A new key with a number above `h`,
   and never below the clock. The one it replaces was of no use to the contact any more,
   so it is replaced at once.
6. **`h` lower than my number,** and my key was delivered more than a minute ago: I say it again.
7. **E12 `refused`, reason 1:** I say it again. For no other reason.
8. **Limits:** said again for 6 or 7 once an hour, made anew once an hour, for each contact. What had
   to wait goes when the hour is over. No number above 2^53 − 1: a contact that claims to hold it
   gets no new key.
9. **What counts for nothing:** a key from a conversation of before, from somebody blocked or
   revoked, or in a group without `to` or for somebody else. A key for me from a member who is
   no contact yet is kept, for its offer may be accepted later.
10. **Over with the access.** A revocation deletes both keys in its transaction and hands A11
    out before A4 and A6. An enrollment that makes the contact anew begins with new keys.
11. **To the transport:** A10 as soon as both keys are there, after A5 for the same remote;
    again at every opening of the lane and with every change. A11 when the access ends, and for the
    old address when a card moves a contact, or an offer made anew does; not at the reset a `HELLO` brings (A6, then A5): a
    contact that starts anew keeps its connections (S5).
12. **Switched off** (`NodeOptions::streams`, off in `inimd` until E13.3): the keys of others are
    kept, mine is not said, `HELLO` does not name `streams`, and there is no A10.

Kept in one table, `stream_key` (migration 0021). Old messages with a key go after 56 days, like
receipts. Whether the transport says of a contact `ready`, `connected`, `idle` or `refused` is in
`Node::stream_state`.

## 4. Criteria

`crates/inim-node/tests/streams.rs`, two to three nodes on the simulated network, with a stream
side that does what E13.3 will do: it holds the keys of A10, and a connection is made if both
sides' fit, else both are told `refused`, 1.

| # | Pass |
|---|---|
| NK1 | Every state of two nodes, one copy that comes back, a clock behind: each exchange ends, and well. With rule 1 or rule 4 left out the search finds the faults they are there for, as proof that it sees them. `nk1_every_state_twice` (two copies, 3 minutes) is run by hand before a change of the rules |
| NK2 | Two who have just met by an invitation: both have A10 with keys that fit within 60 s of the contact, nobody having started anew; at most three messages, and none in the two days after |
| NK3 | A contact whose node knows no streams gets at most 36 messages in 30 days, and none once its `HELLO` came. Wanting one is refused with `no_streams_there` then. It learns of them: they work within a minute, without a restart of the other one |
| NK4 | Two members of a group who are no contacts of each other: nobody says a key in five days; one wants a stream: one message of each, with `to`, and both have A10 within 60 s; the third member has nothing of it; a key without `to` counts for nobody |
| NK5 | A copy comes back (a) with an older key, (b) from before the contact's key, (c) from before its own: they work within ten minutes of the first try; at most five messages, and it stays so |
| NK6 | 100 refusals in an hour, reason 1: one message at once and one when the hour is over; reasons 2 to 5: none |
| NK7 | A contact that sends every number there is, the highest too, as `s` and as `h`, a hundred times: at most two messages an hour from me, no error, nothing changes for others, texts go on; the key it says last counts |
| NK8 | A revocation: A11, A4, A6, A3 in this order, nothing of the keys is in the database; made a contact again: both keys are new; a key that comes late from the conversation of before changes nothing |
| NK9 | A10 comes after A5 for the same remote at a start and after a move; a contact that moves: A11 for the old address before its A6; a contact that starts anew: no A11 |
| NK10 | Either killed at each of seven points: after the start there is one key of each for the other and never another, and both have A10 |
| NK11 | A key said while cut off, on a branch that lost: streams work after the two halves met |
| NK12 | Two planes of `inim-stream` with the keys of A10 connect; with a key from before they say `KeyRefused`, and after the nodes have spoken they connect |
| NK13 | No key in the `Debug` form of A10, in a counter or in an event |
| NK14 | A contact that is away for 30 days has no key waiting for it; when it is back, streams work within a minute. One that asked for the key, and went before the limit was over, gets it when it is back and not before |
| NK15 | A member known from a group alone, both with A10, offers anew with another key at another address (his copy from before his offer came back): A11 for the old address, A6, A5 and A10 for the new one, in this order; both want a stream, and it works within the limit of an hour |

## 5. What the first run shows

| | |
|---|---|
| NK2, 12 pairs, up to 3 s a datagram | after 5 s at most, 2 messages each time |
| NK3 | 33 messages in 30 days; after its `HELLO` none; streams at once when it learned of them |
| NK5, (c), (a), (b) | 2, 1 and 2 s after the start of the copy |
| NK7 | 8 answers in 6 hours to 100 messages |
| NK11 | 52 s after the halves met |

Beside these rows (2 cores, before the first CI run):

- 25 mutations of the rules and of what the node does with them: all seen.
- `tests/streams.rs` with other random numbers (`INIM_SEED` 1 to 4): no red one.
- 21 other programs of `inim-node` once with streams switched on everywhere, 157 rows: three
  differ, and only in what they should (`HELLO` names a feature, A11 comes first at a
  revocation). With streams off, as in `inimd` now, all rows pass unchanged.

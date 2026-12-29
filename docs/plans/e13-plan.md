# E-13 — Stream plane: plan and first results

L1 (first expert), 2026-12-28. Spec v0.13 §7.11, [ADR-026](../adr/ADR-026-streams.md);
criteria: [e13-test-matrix.md](e13-test-matrix.md).

## 1. Where it stands

The draft v0.13 came with a research prototype (1 800 lines of Rust: `quinn-proto`
without a socket over Datagram3, the keys, the two ceilings) and a stand that runs it over
four real routers. It was measured over the router of 2026-12-22. Since then the base
moved to 3.0.0.1 and patches `0024`–`0037` came, some of which decide which way
a message takes. So the first question was whether its numbers still hold.

The prototype is not part of the repository. It builds unchanged against `inim-i2cp`
and `inim-els` of today, and its seven unit tests pass.

## 2. The draft's measurements again, over the router of 2026-12-28

Four fork routers on loopback, two cores; delay, loss and a bottleneck by a research hook
in local builds only. *Usual*: 1.5 s round trip, 0.5 % loss, 200 KB/s of tunnel
messages. *Bad*: 3 s, 2 %, 60 KB/s. The fork is the series up to `0040`. [P]

| | Draft, router of 2026-12-22 | Router of 2026-12-28 |
|---|---|---|
| Another key than the one given inside MLS | refused | refused |
| Connection, usual path | 1.53 s | 1.53 s |
| 2 MiB, usual path, with 0 / 5 / 10 % more loss | 26 / 27 / 32 s | 30 / 30 / 32 s |
| 4 MiB from a local web server, usual path | 43 s | 43 s |
| Messages alone, usual path, `ACK` after (median / 90 %) | 1.52 / 1.53 s | 1.52 / 1.53 s |
| Messages beside a download, usual path | 1.56 / 1.65 s, 110 KiB/s | 1.55 / 1.61 s, 111 KiB/s |
| Messages beside a download, bad path | 3.67 / 3.83 s, 48 KiB/s | 3.69 / 3.87 s, 45 KiB/s |
| Five contacts download at once, no common ceiling | 31 % lost, messages up to 72 s | 43 % lost, messages up to 24 s |
| The same with 384 KiB in flight together | 0.6–0.7 % lost, 2.06 / 2.36 s | 0.5 % lost, 2.11 / 2.19 s |
| A node restarts during a download: guest / host | 14 / 27 s | 16 / 15 s |
| The same without `HELLO` and reset | 107 s / not within 7 min | 106 / 111 s |
| A router restarts, the same connection goes on | 16 / 11 s | 18 / 11 s |
| Revoked during a download | 5 ms, no packet after it | 4 ms, no packet after it |
| An unused connection | silent | silent |

The design holds. What the ratchet patches changed shows in the two restart rows.

**Fork patch `0037` does not disturb a transfer** (row S15, first look). Its rule takes another
way after 0.95 s without an answer, which on these paths is less than one round trip. With
the rule and with the rule switched off:

| | Rule on | Rule off |
|---|---|---|
| A page of 37 KB after pauses of 5 s, usual path (median / 90 %) | 1.74 / 1.80 s | 1.74 / 1.98 s |
| after pauses of 70 s | 1.74 / 1.75 s | 1.74 / 4.19 s |
| 12 MiB, usual path | 106 KiB/s | 105 KiB/s |
| A page, bad path, after 5 s | 3.83 / 8.56 s | 3.78 / 13.40 s |
| 12 MiB, bad path | 48 KiB/s | 48 KiB/s |

Few runs, so the 90 % columns say only that nothing got worse. The draft's author ran it on a
model whose tunnels differ in delay (up to 50 %) and speed (up to 40 %), 300 runs each: no
difference for a download or for pages after a pause, and where the tunnel of a running
download dies the next 300 KB come after 14 s with the rule (90 %: 21 s) and 73 s without
it (147 s), 4 connections of 200 lost without, none with it.

**Silence, restart, outage**, on a model: `quinn-proto` 0.11.19 without I/O between two
nodes, tunnel messages lost, delayed and queued one by one as on the paths above. Written
twice, by the draft's author and by L1 for himself; the figures are L1's, 300 runs a row (restart with the lasting key: 1000).

| | Usual path | Bad path |
|---|---|---|
| One node starts anew, the other sends a `PING` after its `HELLO`: until it knows, reset key of every start | 180 s | 180 s |
| the same, reset key from the stream key (median / 90 % / worst) | 1.5 / 1.9 / 9 s | 3.1 / 4.7 / 15 s |
| Download, network away for 90 s: until new bytes, no `PING` (median / 90 %) | 51 / 77 s | 45 / 82 s |
| the receiver sends one, the sender answers with its own | 3.1 / 3.8 s | 6.4 / 11 s |
| Network away for 150 s, connections lost of 300: no `PING` | 168 | 224 |
| an ordinary `PING` of the sender (it waits for the window) | 198 | 203 |
| `PING`s of both above the window, repeated after 10 and 20 s | 0 | 5 |
| A contact asleep for an hour, the network of the other side changes: silent sessions lost of 300 when that `PING` starts the 180 s | 300 | 300 |
| and when it does not | 0 | 0 |
| The sender's network away for 200 s, it has ended the connection: until the receiver knows, if it does not ask (median) | over an hour | over an hour |
| if it asks after 60 s without a word (median / 90 %, from the network's return) | 44 / 48 s | 47 / 51 s |

And where nobody is told of the outage (no `network.changed`), 1000 runs a row:

| | Usual path | Bad path |
|---|---|---|
| Download, the way dead for 90 s: until new bytes, only the receiver asks (median / 90 %) | 7.5 / 42 s | 14 / 25 s |
| a `PING` every 10 s while something is unacknowledged and nothing comes | 4.8 / 5.8 s | 8.2 / 14 s |
| The way dead for 150 s, connections lost of 1000: only the receiver asks | 208 | 482 |
| with the `PING` every 20 s | 1 | 46 |
| with the `PING` every 10 s | 0 | 10 |
| A program of the host answers while the host's network is away for 290 s, and the host ends the connection: until the guest knows, if nothing more is sent | never | never |
| the `CONNECTION_CLOSE` again at `network.changed` or the guest's next message (median / 90 % / worst) | 0.7 / 1.0 / 11 s | 1.5 / 2.4 / 32 s |
| again at doubling intervals only (median / 90 % / worst) | 36 / 75 / 237 s | 37 / 79 / 541 s |
| the same after an outage of 8 hours (median) | 29 min | 29 min |
| Datagrams of the host in the first hour after the guest knows, if a reset of the guest counted as a word (median of 30 runs) | 7100 | 5100 |
| if it ends the sending: packets of both sides in that hour (most of 1000 runs) | 4 | 6 |
| the same with a reset every 20 ms allowed, as the library has it (300 runs) | 17 | 20 |

So §7.11 has the reset key, the asking, the `PING` after another network and every 10 s,
the kept `CONNECTION_CLOSE`, what counts for the 180 s and what does not. The rows S16 and S18 repeat it over routers.

## 3. What was read, not measured

- `quinn-proto`: what ADR-026 decision 6 says of its published faults;
  `Connection::path_changed` is there for another network.
- NTCP2 closes a session with more than 500 waiting messages (`NTCP2_MAX_OUTGOING_QUEUE_SIZE`),
  also in 3.0.0.1: the reason for the second ceiling stands.
- The engine at `v0.23.0-inim.2` sends a kind-9 event with `imeta` without looking for the
  media component. Its secret for media is not used: L2 found that INIM's queue and
  a key bound to an epoch do not go together (ADR-010).

## 4. Steps

| | What | Result |
|---|---|---|
| E13.1 | Crate `inim-stream`: the plane without I/O, keys, ceilings, congestion control; headers with vectors in `inim-wire`; tests on a path in memory, the scenes of the model above among them; workflow `inim-stream`: RustSec, Android arm64, Windows. Not used by `inimd` yet | **written** (§5); S2, S3, S8 in part, S13's builds and unit tests |
| E13.2 | Delay, loss, bottleneck and "lose N in a row" as a hook of the fork's test image (`INIM_TEST_HOOKS` only) | **complete** (§6): fork patch `0042`, rows TP1–TP10; CI run of record [52582744354](https://github.com/kidulinim/inim/actions/runs/52582744354) |
| the node's part | Keys and when they are said, `streams` in `HELLO`, the types of A10, A11 and E12, migration 0021 (L3, [e13-node.md](e13-node.md)); off in `inimd` until E13.3 | **written**: rows NK1 … NK15 |
| E13.3 | Ports 0 and 1, the second queue, A10, A11, E12 in `inim-transport`; a test program with a lane's options | |
| E13.4 | The rows S1–S12, S15–S17 as a part of `p4` or a job of its own, by its time | the settings of §7.11 decided |
| E13.5 | S13 on SSU2 and the two platforms, S14 between two runners of `real-net` | ADR-026's open points closed |

Independent of the queue until E13.3, which touches `inim-transport`.

## 5. E13.1 — the crate

A plane (`inim_stream::Plane`) is everything between one contact and one lane: at most one
connection of each side, their streams, and the rules of §7.11 about silence. Datagrams and
the time go in, datagrams and events come out. So nine hours of an ssh session without a
word are a test of some milliseconds, and every rule has one. The tests' path
(`tests/support`) is that of §2: tunnel messages lost, delayed and queued one by one.

### What the work on it changed

| | Found | Now |
|---|---|---|
| 1 | The first acknowledgement after an outage may be for a packet from before it. The library takes the outage for a round trip: nothing is held for lost for one and a half times as long, and what is sent is spread over it | measuring begins anew with the first packet that comes (§7.11 item 7) |
| 2 | What was lost before `path_changed` still counted against the new congestion control, which began with 8 packets instead of 32 | packets from before are left out |
| 3 | A packet of the contact that was on its way when the host gave up ended the repeating of the `CONNECTION_CLOSE`. If the reset that answers it is lost, a guest who does not ask waits for a day | told apart by the connection id (item 5) |
| 4 | With a full window the `CONNECTION_CLOSE` never went out (quinn #2785) | it goes above the window |
| 5 | The library's BBR forgets nothing (quinn #3017) | congestion control of our own (ADR-026 decision 8) |
| 6 | A connection without a stream, after the contact's node had started anew: the next stream went out on it and was lost | a `HELLO` is a reason to ask about it, too |
| 7 | An array of the CBOR profile ends at 1 024 items, a folder has up to 10 000 | its entries come one by one |
| 8 | A long packet of no connection was answered with a reset nearly as long, so one that no plane may send | what is longer than a packet is dropped unread |
| 9 | The start, where the window doubles, was looked at once a round, and a round is as long as the queue: on a slow path one download in fifteen had 10 s of queue in its first half minute | it ends as soon as eight packets in a row have waited; in the worst of 200 runs 90 % of the time shows less than 3.7 s, and not 9.3 |

### Silence, restart, outage

As in §2, 300 runs a row, on the crate itself. Seconds, median / 90 % / worst.

| | Usual path | Bad path |
|---|---|---|
| One node starts anew, the other one gets its `HELLO`: until it knows | 1.5 / 2.0 / 11 | 3.1 / 5.0 / 34 |
| Download, the network of both away for 90 s, both told: until new bytes | 2.3 / 2.9 / 5.4 (§2: 3.1 / 3.8) | 4.9 / 7.8 / 27 (§2: 6.4 / 11) |
| the same, 150 s | 2.3 / 3.0 / 7.4 | 4.8 / 7.2 / 18 |
| Nobody told, 90 to 99 s | 7.5 / 11 / 14 | 9.7 / 15 / 30 |
| Nobody told, 150 to 159 s | 7.1 / 11 / 16 | — |
| The host gave up, the guest waits for a file: from the network's return until it knows | 1.4 / 1.8 / 2.7 | 2.9 / 4.2 / 8.6 |
| The host gave up, the guest does not ask: after `network.changed`, or the guest's next message | 0.8 / 1.0 / 11 | 1.5 / 2.6 / 12 |
| the same without either | 41 / 41 / 201 | 42 / 43 / 202 |
| Packets of both in the hour after that, a message every 10 s | at most 8 | at most 8 |

No connection was lost in any of these runs but the ones that are given up on purpose.

### Speed, and what waits behind it

Guests who all load from one host for two minutes, 16 runs a row (`Rounds` 100): KB/s of all together, and
how long a datagram waits at the slowest place (median / 90 %). *Good*: 0.6 s round trip, 0.1 %
loss of a message in a tunnel, 500 KB/s; *slow*: 1.5 s, 0.5 %, 25 KB/s with room for 12 s.

| Path, guests | `Rounds` | BBR of the library | Cubic |
|---|---|---|---|
| good, 1 | 360, 0.04 / 0.08 s | 377, 0.04 / 0.08 s | 98, 0.00 / 0.02 s |
| good, 5 | 420, 0.19 / 0.29 s | 421, 0.21 / 0.30 s | 417, 0.17 / 0.28 s |
| usual, 1 | 137, 0.10 / 0.27 s | 142, 0.11 / 0.29 s | 49, 0.00 / 0.07 s |
| usual, 2 | 162, 0.53 / 0.92 s | 165, 0.60 / 0.95 s | 100, 0.03 / 0.18 s |
| usual, 5 | 164, 0.53 / 0.89 s | 165, 0.56 / 0.93 s | 163, 0.48 / 0.84 s |
| bad, 1 | 39, 0.93 / 2.1 s | 42, 1.4 / 2.3 s | 27, 0.08 / 0.46 s |
| bad, 2 | 42, 1.7 / 2.8 s; 6 % find no room | 43, 2.5 / 3.0 s; 14 % | 41, 2.1 / 3.0 s; 7 % |
| slow, 1 | 20, **1.5** / 2.2 s | 19, **7.3** / 9.6 s | 19, 10 / 11 s |
| slow, 2 | 21, **2.6** / 3.7 s | 19, **6.9** / 9.6 s | 14, 12 / 12 s; 15 % |
| slow, 5 | 21, 5.1 / 6.8 s | 20, 8.8 / 10 s | 13, 12 / 12 s; 16 % |

**The round trip of a way that wanders.** On the bad path the round trip is between 1 and 5 s
by itself. With the shortest of the last 16 for the window, one lucky round made it too small,
and one run in twenty reached half the usual speed. So the round trip is taken from the rounds
with a small window alone (ADR-026 decision 8). 600 runs of 90 s a row (slow, 5: 200): KB/s, the
speed of the slowest 5 % of the runs, and the wait (median / 90 %).

| Path, guests | shortest of 16 | second shortest | from the rounds with a small window |
|---|---|---|---|
| bad, 1 | 37, **18**; 0.8 / 1.9 s | 39, 29; 1.1 / 2.2 s | 38, **27**; 0.9 / 2.1 s |
| slow, 1 | 21; 1.6 / 2.4 s | 21; **2.7** / 3.5 s | 20; **1.6** / 2.2 s |
| slow, 2 | 21; 2.1 / 3.4 s | 21; 3.7 / 4.8 s | 21; 2.5 / 3.2 s |
| slow, 5 | 21; 3.8 / 5.3 s | 20; 6.9 / 7.7 s | 21; 5.0 / 6.1 s |

BBR of the library on the bad path: 41, 36; 1.4 / 2.3 s. The price: guests who load together
on a slow path have more waiting there than with the shortest, less than with the second
shortest. E13.4 decides on the network.

A page of 37 KB on the usual path, from the request to its last byte: 2.4 s (median of 120),
beside a download of the same contact 2.5 s. A model says which way is worth trying first,
not how fast I2P is: that is E13.4 and S14.

The table again: `INIM_STREAM_RUNS=16 cargo test --release -p inim-stream --test s3_speed --
--ignored --nocapture`; the scenes: `INIM_STREAM_RUNS=300` with `--test s2_silence`.

### For E13.3

- The plane of a contact is a task of its own; a panic in it ends that contact's connections.
- `connect` only to a warm contact, `heard` for every frame on port 0, `hello` for a `HELLO`,
  `network_changed` for `network.changed`; to forget a contact the plane is dropped.
- `expect` is set by whoever waits for an answer or for the bytes of types 1 and 5.
- One `Budget` a lane, one `Places` a profile.

## 6. E13.2 — a stand that delays and loses

The routers of the stand run on one machine: a message comes at once and is never lost. Fork
patch `0042` gives every tunnel a way of its own, in the test-hook image only. The option
`inim.test.path=<file>` names a file that is read again when it changes, so a row can take the
network away or lose the next 450 messages while a transfer runs. Its words are at the top of
`libi2pd/TestPath.h`.

**Where it acts.** In `TunnelGateway::SendBuffer`. Every tunnel message passes it once at the
first router of an outbound and once at the first router of an inbound tunnel, so twice
on its way to the contact and four times there and back. The research hook of §2 sat in the
Destination and gave all its messages one queue. Here each tunnel has its own, as in I2P, and
what the router sends for itself (tunnel tests, LeaseSets, lookups) waits and is lost with the
rest: a tunnel that is bad enough is replaced, as it would be.

**What a tunnel can have**, one by one or together:

| | Why |
|---|---|
| delay, jitter, a speed and a queue as long as a given time | the paths of §2 |
| tunnels that differ, by up to a given factor | a transfer changes its tunnels every ten minutes and more often after `0037` |
| others' traffic: the speed changes, by up to a factor both ways, every so many seconds | `Rounds` has to give way and to come back |
| losses in bursts, the share as before | one lost message is one lost packet, half of half a second is something else to a congestion control |
| standing still for some seconds | a router with much to do; `0037` and the 180 s look at silence |
| "lose the next N", "away" | rows S7, S16 |
| a Java router's rule | below |

**A Java router has no queue for a tunnel.** `SyntheticREDQueue` drops by what would wait if
the tunnel had only its share: 24 to 37 KB/s in a router that gives others 48 to 128 KB/s, a
quarter of what a faster one gives (32 KB/s and more), 85 KB/s and more from 2 MB/s on
(`TunnelDispatcher.getMaxPerTunnelBandwidth`). `TestRed` is that rule: given the same 160 000
messages in 16 kinds of load it and the class of the Java router took the same decision each
time. The rule is milder than the share says:

| Load, in shares | 1 | 1.2 | 2 | 4 |
|---|---|---|---|---|
| passes | all | 99.8 % | 92 % | 73 % |

So there a way shows no delay before it loses, and a download that takes more than its share
gets it, with losses. `Rounds` looks at both. How much of the network is Java's is counted in
`real-net` before E13.4 decides on it.

**The line out of the router.** On loopback a socket takes everything at once, the queue of
an NTCP2 session never grows, and "no session was closed for its queue" (S10, S17) would
always hold. `line` gives all NTCP2 sessions of a router one speed. Five downloads without
the common ceiling over 60 KB/s: an NTCP2 session was closed for more than 500 waiting
messages, five times in 75 s.

**First look**, four routers, the path *usual*, the research prototype of §1: connected after
1.53 s as in §2; 2 MiB with 0 / 5 / 10 % more loss in 28 / 30 / 36 s (§2: 30 / 30 / 32); 4 MiB
from a web server 48 s (43).

**Ready paths** in `i2pd-fork/scripts/paths`: `usual`, `bad`, `slow` as in the matrix;
`usual-others` and `slow-others` with tunnels that differ and others' traffic; `usual-bursts`
and `bad-bursts`; `java-35` and `java-85`; `line`. The rows of the matrix are judged on the
paths they name. The others tell whether the settings of §7.11 hold where the
model has not been.

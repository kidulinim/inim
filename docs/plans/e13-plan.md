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
| E13.1 | Crate `inim-stream`: the plane without I/O, keys, ceilings, headers with vectors, unit tests on a link in memory, the scenes of the model above among them; the RustSec check in `core`. Not used by `inimd` yet | S2, S3, S8 in part, S13's builds |
| E13.2 | Delay, loss, bottleneck and "lose N in a row" as a hook of the fork's test image (`INIM_TEST_HOOKS` only) | |
| E13.3 | Ports 0 and 1, the second queue, A10, A11, E12 in `inim-transport`; a test program with a lane's options | |
| E13.4 | The rows S1–S12, S15–S17 as a part of `p4` or a job of its own, by its time | the settings of §7.11 decided |
| E13.5 | S13 on SSU2 and the two platforms, S14 between two runners of `real-net` | ADR-026's open points closed |

Independent of the queue until E13.3, which touches `inim-transport`.

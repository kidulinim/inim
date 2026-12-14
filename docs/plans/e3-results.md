# E-3 results — datagrams against streaming (ADR-002)

**Verdict: PASSED.** Decision: **A (datagram-first)**. CI run of record:
[49144302859](https://github.com/kidulinim/inim/actions/runs/49144302859) on commit `6d83286b71503e1b4796d41b10e462f359702341`, 28/28 modes PASS (job `e1`, 2 h 11 min),
V7/V8 ok; the local runs agreed.

- **Criteria:** [`e3-test-matrix.md`](e3-test-matrix.md), fixed before the
  first CI run. **Design:** [`e3-data-plane.md`](e3-data-plane.md).
- **Decision record:** [ADR-002](../adr/ADR-002-data-plane.md).
- **Lane:** L2 stand. No router change: fork patches `0001–0019` as they are.

## Evidence of record

CI run of record: [49144302859](https://github.com/kidulinim/inim/actions/runs/49144302859) on commit `6d83286b71503e1b4796d41b10e462f359702341`, job `e1` 28/28 PASS
(V7/V8 ok), mode `e3` in `runs/6d83286b71503e1b4796d41b10e462f359702341/e1/49144302859-1/e3-20261213T200730Z/e3.txt`. Rows `OK(e3)`, as recorded:
`0: no test hooks configured (no inim.test.* in srv/cli i2pd.conf)`;
`C0: 14 owner LeaseSets accepted; S and E on every floodfill; 14 key ring
entries; every sender resolved its receiver; C's echo stream open`;
`1: warm: Datagram2, Datagram3 and streaming each delivered and answered
>= 99 of 100 (rtt p95 d2=3 d3=2 st=1010 ms)`;
`2: cold: the first unit of each of 9 fresh senders delivered (3 x Datagram2,
3 x Datagram3, 3 x streaming SYN)`;
`3: burst of 10 from a fresh sender: Datagram2 1/10 and Datagram3 2/10 at once
(srv: 9 and 8 'come too often'), 10/10 each after one retry; streaming 10/10
echoed`;
`4: 1 MiB both ways of sending: windowed Datagram3 3768 KiB/s (256/256 chunks
intact), streaming 2766 KiB/s (SHA-256 equal)`;
`5: revocation (F-4 on srv): delivered before; after the removal nothing
delivered on either path, a new SYN unanswered (sender's MessageStatus 1/4)`;
`6: srv.log: sender check on for S only; all 485 checked datagrams bound
(>= 485)`;
`7: I2CP payload for a 256-byte unit: Datagram2 471, Datagram3 313, streaming
data 301, SYN 221 bytes`;
`OK(V7): srv_identity == Local address in srv.log`;
`DONE (measurements recorded; criteria checked in e1-run.sh)`.
`python3 i2pd-fork/scripts/e3-decision.py runs/6d83286b71503e1b4796d41b10e462f359702341/e1/49144302859-1/e3-20261213T200730Z/e3.txt`:
`D1 rows 1, 2, 4, 5 OK: True`;
`D2 warm p95: Datagram2 3 ms, Datagram3 2 ms <= stream 1010 + 50 ms: True`;
`D3 throughput: Datagram3 3768 KiB/s >= 50 % of stream 2766 KiB/s: True (136 %)`;
`decision: A (datagram-first)`.

## Local runs (2026-12-14)

Ubuntu 24.04, 2 cores; the test-hook build of fork patches `0001–0019` (the
`build` job's steps, see [f10-results.md](f10-results.md)); four routers on
loopback, netid 77; every LeaseSet an Encrypted LeaseSet2 with per-client
DH authorization. Two runs of the final code (A, B) and one development run
(0: the burst retry still came after 30 s instead of 3 s; its rows checked
afterwards with the same verdict block). Each run takes 5.5–7 min.

Times are milliseconds on the stand: hop latency is negligible on loopback,
so they show the protocols' own costs, not the I2P network's latency.

### Stand rows

| Row | Run 0 | Run A | Run B |
|---|---|---|---|
| 0 no test hooks | OK | OK | OK |
| C0 gate (14 owners, floodfills, key ring, resolution, echo stream) | OK | OK | OK |
| 1 warm ≥ 99/100 on every path | OK | OK | OK |
| 2 cold 9/9 first units | OK | OK | OK |
| 3 burst 10/10 after one retry; streaming 10/10 | OK | OK | OK |
| 4 throughput complete and intact | OK | OK | OK |
| 5 revocation | OK | OK | OK |
| 6 srv.log: all checked datagrams `bound` | OK (485) | OK (485) | OK (485) |
| 7 overhead recorded | OK | OK | OK |
| V7, secret scan | OK | OK | OK |

### Numbers

| | Run 0 | Run A | Run B |
|---|---|---|---|
| **Warm**, 100 each: round trip p50 / p95 / max | | | |
| Datagram2 + Datagram3 `ACK` | 3 / 5 / 4011 | 4 / 5 / 7 | 3 / 4 / 35 |
| Datagram3 + Datagram3 `ACK` | 3 / 3 / 4 | 3 / 4 / 4 | 3 / 5 / 9 |
| Stream message + echo | 9 / 10 / 11 | 10 / 11 / 1492 | 10 / 122 / 1019 |
| Stream retransmissions (client) | 0 | 1 | 4 |
| **Warm** one-way p50 / p95: D2, D3, stream | 2/2, 1/2, 2/3 | 2/3, 2/2, 2/3 | 2/2, 1/2, 2/118 |
| **Cold**, first unit of a fresh sender, round trip | | | |
| Datagram2 (3 senders) | 7, 13, 8 | 5, 6, 46 | 4, 8, 5051 |
| Datagram3 (3 senders) | 43, 8, 10 | 6, 7, 6 | 9, 8, 8 |
| Stream: SYN with the message → echo | 313, 619, 163 | 313, 312, 310 | 312, 1319, 312 |
| **Burst** of 10 at once, fresh sender | | | |
| Datagram2: at once / after one retry | 1 / 10 | 1 / 10 | 1 / 10 |
| Datagram3: at once / after one retry | 3 / 10 | 1 / 10 | 1 / 10 |
| srv "Incoming sessions come too often" (D2, D3) | 9, 7 | 9, 9 | 9, 9 |
| Stream: all 10 echoed after (retransmissions) | 3030 ms (18) | 1031 ms (9) | 1027 ms (9) |
| **Throughput**, 1 MiB, KiB/s | | | |
| Datagram3, 4 KiB chunks, window 8 | 2565 | 1630 | 1666 |
| i2pd's streaming sender | 2278 | 1554 | 1595 |
| **Revocation** (F-4 on srv) | | | |
| delivered before / after, datagram | yes / no | yes / no | yes / no |
| delivered before / after, open stream | yes / no | yes / no | yes / no |
| new SYN after removal answered | no | no | no |
| sender's `MessageStatus` after removal | 1, 4 | 1, 4 | 1, 4 |
| **Overhead**, I2CP payload bytes for 256 bytes | | | |
| Datagram2 / Datagram3 / stream data / empty SYN | 471 / 313 / 301 / 220 | 469 / 313 / 301 / 221 | 470 / 313 / 301 / 221 |

### Decision rule on the local runs

`i2pd-fork/scripts/e3-decision.py` on runs A and B: `decision: A
(datagram-first)`. Run 0's log has no rows (the verdict block came later).

| # | Test | Run 0 | Run A | Run B |
|---|---|---|---|---|
| D1 | rows 1, 2, 4, 5 pass for datagrams | yes | yes | yes |
| D2 | warm p95: D2 ≤ stream + 50, D3 ≤ stream + 50 | 5, 3 ≤ 60 | 5, 4 ≤ 61 | 4, 5 ≤ 172 |
| D3 | D3 throughput ≥ 50 % of streaming | 113 % | 105 % | 104 % |

→ **A (datagram-first)**, as proposed in ADR-002; to be confirmed on the CI
run of record.

## What the numbers say

- **Both paths are reliable warm.** 300 of 300 units arrived in every run.
  The tail differs: a stream message waits for the stream (pacing, the
  client's retransmission after 1 s): p95 up to 122 ms and maxima around
  1–1.5 s, where the datagram p95 stayed at 3–5 ms. One Datagram2 in run 0
  took 4 s (not traced).
- **A new stream answers late.** i2pd's streaming sender paces the first
  data of a new stream: the echo of the message carried in the SYN came back
  after about 310 ms in almost every case, although the SYN itself arrived
  in 5–7 ms. A first datagram was answered in 4–46 ms. On the real network
  the pacing adds to round trips of seconds.
- **A first message can be slow either way.** One fresh Datagram2 sender
  (run B) needed 5 s: its copy of S's LeaseSet had expired since it
  resolved S at setup, and its router looked the LeaseSet up again before
  sending. One SYN (run B) was dropped by E's New Session limit and came
  through on the client's retransmission after 1 s.
- **A burst of first messages loses all but one.** The receiver accepts one
  New Session per 200 ms: of 10 units sent at once by a fresh sender, 1 (in
  one case 3) arrived; srv logged one "Incoming sessions come too often" per
  drop. A single retry round after 3 s delivered the rest, since by then the
  session was established. Streaming hits the same limit (9–18 drops on
  E) and recovers by retransmission. The frame layer must therefore send
  one unit to a new peer and wait for its `ACK` before the rest.
- **Datagrams carry bulk data as well as streaming.** A window of 8 × 4 KiB
  Datagram3 chunks with one `ACK` each moved 1 MiB at 104–113 % of i2pd's
  streaming sender, with no retransmission, on every run.
- **Revocation is silent.** After `allowlist.remove` nothing passed on
  either path, and the sender's router still reported `MessageStatus` 4
  (sent) for the datagram. Only missing `ACK`s show it, for both options.
- **Datagram3 is the cheap proven form.** With the F-9 check on, all 485
  datagrams S received were `bound`, the first unit of every fresh sender
  included. A Datagram3 costs 313 I2CP bytes for 256 bytes of payload, a
  Datagram2 469–471 (the Destination and the signature), a stream data
  packet 301 (after a SYN of 220).

## Checks of the verdict block

The block in `e1-run.sh` was run on run 0's log with one marker changed at a
time; the matching row, and only that row, printed FAIL:

| Changed | Row |
|---|---|
| warm Datagram2 delivered = 98 | 1 |
| a cold Datagram3 sender not delivered | 2 |
| burst Datagram3 9/10 after the retry | 3 |
| streaming burst 9 echoed | 3 |
| one chunk not intact (255/256) | 4 |
| a datagram delivered after revocation | 5 |
| a new SYN answered after revocation | 5 |
| one F-9 line `no_leaseset` instead of `bound` | 6 |
| Datagram3 overhead missing | 7 |
| nothing changed | none (all OK) |

## Regression

Changes outside the mode: srv's server tunnel port is 20191 in `e3` only
(65535 otherwise), and `e3` keeps `srv-tunnels.conf` with srv's I2CP on. With
the same build: `case1` (server tunnel) and `dg1` (srv I2CP, no server
tunnel) PASS; `e1-selftest.sh` ALL PASS (156).

## Not covered

See the design, §4: real-network latency, units above 4 KiB (E-10), a
Datagram3 after the receiver's copy of the sender's LeaseSet expired (the
ADR's Datagram2 retry covers it), Java routers (E-9), Android cost (E-8).

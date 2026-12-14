# E-3 test matrix — datagrams against streaming (ADR-002)

Criteria are fixed before the first CI run and not revised after it without
an owner decision (same rule as E-1, E-2, E-4, E-6, F-4, F-9). Written on
2026-12-14 together with the code that checks them.

- **Spec:** v0.11, Appendix C E-3 ("Datagram2/3 vs streaming: latency
  (cold/warm), delivery rate, throughput, MTU — decides ADR-002"); §7.4; §8.
  Register: AC-P1-E03 (the measurements) and AC-P1-G01 (ADR-002 decided).
- **Design:** [`e3-data-plane.md`](e3-data-plane.md).
  **Results:** [`e3-results.md`](e3-results.md).
- **Lane:** L2 stand. No router change; fork patches `0001–0019` as they are.
- **Mode:** `e1-run.sh e3`, one of the stand modes of the CI job `e1`.

## Stand rows

Checked by `e1-run.sh` from the probe's markers and srv's log; every row
prints `OK(e3): <row>:` or `FAIL(e3): <row>:`. A FAIL row fails the mode.
These rows say that the measurement is complete and valid; the decision
rule below reads the numbers.

| Row | Criterion |
|---|---|
| 0 | No test hooks configured (no `inim.test.*` in srv's or cli's `i2pd.conf`) |
| C0 | 14 owner LeaseSets accepted (F-12 lines on their routers); S's and E's LeaseSets on every floodfill; 14 key ring entries set; every sender resolved its receiver; C's echo stream open (i2pd's SYN reply) |
| 1 | Warm: of 100 units each, ≥ 99 Datagram2 and ≥ 99 Datagram3 delivered to S and answered by S's Datagram3 within 10 s each; ≥ 99 stream messages delivered to the application and echoed back within 10 s each |
| 2 | Cold: the first unit of each of 9 fresh senders delivered within 30 s (3 × Datagram2, 3 × Datagram3, 3 × streaming SYN carrying the message) |
| 3 | Burst of 10 at once from a fresh sender: Datagram2 and Datagram3 each 10/10 delivered after one retry round of what was missing after 3 s (the first-pass count and srv's "Incoming sessions come too often" lines are recorded); streaming 10/10 echoed within 60 s |
| 4 | 1 MiB windowed Datagram3 (4 KiB chunks, ≤ 8 unacknowledged): complete, 256/256 chunks intact at S; 1 MiB streamed by i2pd: complete, SHA-256 equal to what the application sent |
| 5 | Revocation (F-4 on srv, control channel): with C's key on the allowlists of S and E, one Datagram3 and one stream message delivered; `allowlist.remove` on S and on E answers `revoked: 1`; afterwards within 15 s no Datagram3 reaches S, nothing reaches the application over the open stream, a new SYN is not answered |
| 6 | srv.log: "datagram sender check on" for S only (one line); every per-datagram F-9 line `bound`, at least 485 of them (all datagrams S received) |
| 7 | Overhead recorded: I2CP payload bytes of a 256-byte unit as Datagram2, Datagram3, stream data packet, and of the empty SYN |

V7 (srv identity: E's `Local address` in srv.log) and the secret scan run as
for every mode; V8 requires `OK(V7)`, `OK(e3): 0:` … `OK(e3): 7:` and
`DONE (measurements recorded`.

## Decision (ADR-002)

Applied to the numbers of the CI run of record, in
[`e3-results.md`](e3-results.md), by `i2pd-fork/scripts/e3-decision.py <e3.txt>`:

| # | Test | Meaning |
|---|---|---|
| D1 | Rows 1, 2, 4, 5 pass for the datagram paths | datagrams are delivered warm and cold, carry bulk data and stop at revocation |
| D2 | Warm round trip p95 of Datagram2 and of Datagram3 each ≤ the stream echo's p95 + 50 ms | a datagram plus its `ACK` is not slower than a stream message |
| D3 | Windowed Datagram3 throughput ≥ 50 % of the streamed throughput | a simple window over datagrams is in the same class as i2pd's streaming sender |

- D1, D2 and D3 hold → **A (datagram-first)** is decided; B is not
  implemented; C stays rejected.
- D1 fails for a datagram path → no decision: the owner chooses between A with
  a reworked frame layer and B.
- Only D2 or D3 fails → A for messages; how files travel goes back to the
  owner (B for files only, or a better window for A).

The burst (row 3), cold times and overhead (row 7) are not tests of the
decision. They set requirements for the frame layer (Phase 5) and the
choice between Datagram2 and Datagram3 within A, recorded in ADR-002.

## How the rows were checked to fail

The verdict block was run on the first local log with one marker changed at
a time (warm delivered 98, a cold sender not delivered, burst 9/10, a chunk
missing, a delivery after revocation, a non-`bound` F-9 line, a missing
overhead value): the matching row printed FAIL and the mode failed each
time. Results in [`e3-results.md`](e3-results.md).

## Not covered

Real-network latency, units above 4 KiB (E-10), a Datagram3 after the
receiver's copy of the sender's LeaseSet expired, Java routers (E-9),
Android cost (E-8). See the design, §4.

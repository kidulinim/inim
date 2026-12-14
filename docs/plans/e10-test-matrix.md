# E-10 test matrix — datagram size and the frame size (MTU)

Criteria and the decision rule are fixed before the first CI run and not
revised after it without an owner decision (same rule as E-1…E-6, E-3, F-9).
Written on 2026-12-14 together with the code that checks them.

- **Spec:** v0.12 Appendix C E-10 ("Does a Datagram path accept ≥ 8 KB
  reliably; fragmentation thresholds" — "MTU fixed"); §6.3; ADR-021 open
  item 2; ADR-002. Register: AC-P1-E10; AC-P1-G03 (owner, 2026-12-14: E-10
  belongs to the Phase 1 exit gate).
- **Design:** [`e10-datagram-size.md`](e10-datagram-size.md).
  **Results:** [`e10-results.md`](e10-results.md).
- **Lane:** L2 stand. No router change; fork patches `0001–0019` as they are.
- **Mode:** `e1-run.sh e10`, one of the stand modes of the CI job `e1`.

## Stand rows

Checked by `e1-run.sh` from the probe's markers and srv's log; every row
prints `OK(e10): <row>:` or `FAIL(e10): <row>:`. A FAIL row fails the mode.

| Row | Criterion |
|---|---|
| 0 | No test hooks configured (no `inim.test.*` in srv's or cli's `i2pd.conf`) |
| C0 | Both owner LeaseSets accepted (F-12); S's LeaseSet on every floodfill; C's key ring entry for S set; C resolved S |
| 1 | Sweep: Datagram3 ≥ 9/10 delivered and answered at each of 256, 1024, 2048, 3072, 4096, 6144, 8192, 10240, 12288, 16384, 24576, 32768, 49152, 61440 B; Datagram2 ≥ 4/5 at each of 1024, 4096, 8192, 16384, 32768, 61000 B; ≥ 98 % of all 170 units; the garlic length at srv read for every size. (A size that does not pass shows 0 of 10; a single late unit is the stand: one in a local run.) |
| 2 | Aligned: for n = 1…10, the payload of 956 + 996·(n−1) − overhead − 16 bytes (overhead: median of row 1, per type) delivered 3/3 as Datagram3 and as Datagram2, and its median garlic length at srv fits exactly n tunnel messages |
| 3 | Throughput: 1 MiB of Datagram3 with 64 KiB in flight (retry after 3 s) completes at each of 7 sizes (2, 4 and 7 tunnel messages from row 2, 8, 16, 32, 60 KiB) |
| 4 | Limits: 62 300 B delivered ≥ 4 of 5; 62 608 B (I2CP payload 62 680, under I2CP's limit) delivered 0 of 3, each dropped at C's router with "Garlic: Payload length … is too long" (≥ 3 such lines); 62 700 B (I2CP payload 62 772, over I2CP's limit) delivered 0 of 3 with `MessageStatus` 5 for each; the LeaseSet a session bundles after a change measured (> 0 bytes) |
| 5 | srv.log: "datagram sender check on" for S only (one line); every per-datagram F-9 line `bound`, at least 200 |
| 6 | Overhead recorded: garlic bytes over the payload for Datagram3 and Datagram2 |

Recorded, not tested: one-way times and round trips per size, the throughput
in KiB/s, retransmissions and New Session drops per size, the sender's
`MessageStatus` for a refused datagram, delivery of 62 300 B right after a
LeaseSet change, a 16-unit burst after the refusals.

V7 (srv's store hash: S's F-12 accept line) and the secret scan run as for
every mode; V8 requires `OK(V7)`, `OK(e10): 0:` … `OK(e10): 6:` and
`DONE (measurements recorded`.

## Decision (frame size)

Applied to the CI run of record by `i2pd-fork/scripts/e10-decision.py
<e10.txt>` (design, §3):

- needs rows 1, 2 and 4 OK and the aligned sizes of row 2;
- E_p(n) = S(n) / (1028 · (n + 1) / (q^n · q)), q = (1 − p)^6, S(n) the
  Datagram2 payload of row 2;
- n* = the largest n in 1…10 with E_p(n) ≥ 0.95 · max E_p for p = 0.002
  and for p = 0.01;
- **frame size = S(n*)** bytes of datagram payload (fits n* tunnel messages
  as Datagram2 and as Datagram3).

If a needed row fails or no n meets both loss rates, there is no frame size
and the owner decides.

## Not covered

Loss on the I2P network by size (model only), Java routers (E-9), tunnels
longer than one hop on the stand. See the design, §5.

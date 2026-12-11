# F-9 results — Datagram2 and Datagram3 over I2CP

**Verdict: PASSED.** Unit test (with ASan), mutations M1–M11 killed, the
local stand runs and full CI 25/25 (incl. `dg1`) pass on the run of record.

- **Design:** [`f9-datagrams.md`](f9-datagrams.md).
- **Criteria:** [`f9-test-matrix.md`](f9-test-matrix.md), fixed before the
  first stand run.

| Field | Value |
|---|---|
| i2pd base | 2.61.0, commit `635b013a612ff47278ef02acf8580a28e10e26c5` (pinned) |
| Fork patches | `i2pd-fork/patches/0001–0013`; F-9 = `0012`, hardening `0013` |
| Toolchain | g++ 13.3.0 (Ubuntu 24.04), Boost 1.83, OpenSSL 3.0.13 |
| Unit tests | `tests/test-datagram-sender` (P1–S3) and `tests/test-ratchet-static-key`, both builds; the nine earlier fork tests unchanged and passing (11 total) |
| Stand | E-1 loopback network (netid 77), F-8 setup: I2CP and control channel on Unix sockets. Owner sessions S (`inim.requireDatagramSender`) and S2 on `srv`, C and T on `cli` |
| Runner | `e1-run.sh dg1`; CI suite 25 modes (`dg1` added); rule self-test `e1-selftest.sh` 156 checks (unchanged) |
| Evidence | CI job `e1`; raw logs in the `ci-evidence` branch, `runs/<commit>/e1/<run-id>/dg1-<time>/` |

## Evidence of record
`ce31d2e` is the code commit as delivered (patch `0012` applied with `git am`, tree
`2d073e4c34b893efe419bed7a84d9fe07ae182d2`), merged to `main` unchanged.

| Run | Code | Result |
|---|---|---|
| CI [48592462372](https://github.com/kidulinim/inim/actions/runs/48592462372) (run of record) | `e234e74062973673c4d0e23a57a88cf2547f5d0c` | `success`. **25/25 modes PASS, V1–V8 ok, 13 patches, 11 unit tests all checks passed in both builds. Covers `0012` (F-9) + `0013` (hardening, static key read only for X25519) + the e1 harness fix (stand stopped on every exit, port + leak guards). All 25 stands READY on the first start, no `HARNESS LEAK`, no `E1_STAND_PORTS_BUSY`; `elsrevoke` criterion 1 PASSED** (raw logs `evidence branch, `runs/e234e74062973673c4d0e23a57a88cf2547f5d0c/e1/48592462372-1/` |
| CI [48447136011](https://github.com/kidulinim/inim/actions/runs/48447136011) (F-9 only, superseded) | `ce31d2ec2d2892252c54778ea626bcbf6b770adf` | `success`. **25/25 modes PASSED** — build 6 min, e1 116 min; 12 patches (`patches.sha256`), 10 unit tests including `test-datagram-sender`: all checks passed in both builds; V1–V8 ok. `dg1` PASS with all criteria (0–9, C0, V7): 4 `bound` (C 3, T 1), 2 `key_mismatch` (C claiming T), drop report `key_mismatch=1`, on(S)=1 on(S2)=0, control 9 no F-9 line; raw logs `runs/ce31d2ec…/e1/48447136011-1/dg1-20261210T031444Z/` in the `ci-evidence` branch |


Pending: the CI run on the commit in `main`.

## Level 1 — unit test and mutations (local, 2026-12-09)

Fresh checkout of the pinned commit, `apply-patches.sh` → `OK: 12 patch(es)
applied`; the tree after `git am` is identical to the development tree.

| Build | Result |
|---|---|
| Regular (`make`) | clean; `i2pd version 2.61.0 (0.9.70)`; all ten fork unit tests `all checks passed` |
| `-DINIM_TEST_HOOKS` (`make clean` first) | clean; hook symbols present (V6b); all ten fork unit tests `all checks passed` |
| `test-datagram-sender` with `-fsanitize=address,undefined` (InimDatagram.cpp and I2CP.cpp instrumented) | `all checks passed`, no report |

Mutations (each applied alone, library and test rebuilt):

| Mutant | Result |
|---|---|
| M1 drop passed on | killed: I3 |
| M2 no identity check of the LeaseSet | killed: D3-5 |
| M3 prelude = sender's hash | killed: D2-3 |
| M4 trailing bytes accepted | killed: G2 |
| M5 FLG ≠ 0 accepted | killed: G1 |
| M6 `FindLeaseSet` | killed: I10 (a lookup was posted) |
| M7 no payload limit | killed: S2 |
| M8 key mismatch falls back to the signature | killed: D2-2 |
| M9 `Encrypt` on a LeaseSet without an X25519 key | killed: D3-9 (SIGSEGV) |
| M10 Datagram3 without a session accepted | killed: D3-3 |
| M11 option ignored | killed: I2 |

Payload limit (U2), small program under AddressSanitizer,
`SendMsgTo` with 65 000 bytes:

- without the check: `heap-buffer-overflow … WRITE of size 65000` in
  `memcpy` ← `I2CPDestination::SendMsgTo` (`I2CP.cpp`);
- with it: returns, no report (S1–S3 check the limit in the unit test).

## Level 2 — stand mode `dg1` (local, 2026-12-10, test-hook image with `0001–0012`)

Three local runs; the setup was corrected twice before delivery, the criteria
not at all ([matrix](f9-test-matrix.md#level-2--stand-mode-dg1)).

| Run (UTC) | Setup | Result |
|---|---|---|
| 1, 00:00–00:06 (after the midnight guard) | no warm-up | 1, 3–9 and C0 pass; **2 FAIL**: C's Datagram2 never reached S's check (no F-9 line), `srv.log` 00:03:47 `Garlic: Incoming sessions come too often`. C's first message (1) had needed 10 s (sent 00:03:36, checked 00:03:46), so 1 and 2 arrived as two New Sessions within 200 ms and upstream dropped the second. Transport fact, not F-9 → warm-up added |
| 2, 00:07–00:13 | warm-up C↔S, T↔S, C↔S2 | 0, C0, 1–8 pass; **9 FAIL**: C's datagram to S2, 70 s after the C↔S2 warm-up, `srv.log` 00:12:15 `Flags/static section AEAD verification failed` / `Can't handle ECIES-X25519-AEAD-Ratchet message` (the tag was no longer known; S2 has no F-9 check) → C↔S2 warm-up removed; observation for E-3/E-5 |
| **3, 00:17–00:22** | warm-up C↔S, T↔S | **PASS: 0, C0, 1–9, V7, secret scan clean**; 5 min 40 s from stand start to the end of the probe |

Run 3, `srv.log` (F-9 lines, complete):

```text
00:19:18 info  I2CP: F-9: datagram sender check on for zk42ecft…tsdq          (S; none for S2)
00:20:28 debug I2CP: F-9: datagram3 from dcnvw5mt…gexq: bound                  (1, C)
00:20:28 debug I2CP: F-9: datagram2 from dcnvw5mt…gexq: bound                  (2, C)
00:20:33 debug I2CP: F-9: datagram3 from 7dwrb4hf…rp3q: bound                  (4, T)
00:20:34 debug I2CP: F-9: datagram3 from 7dwrb4hf…rp3q: key_mismatch           (5, C claiming T)
00:20:34 warn  I2CP: F-9: datagram sender check dropped 1 datagram(s) since last report;
               totals bound=3 signed=0 malformed=0 no_session=0 no_leaseset=0 key_mismatch=1 bad_signature=0
00:21:04 debug I2CP: F-9: datagram2 from 7dwrb4hf…rp3q: key_mismatch           (6, C claiming T; no report: within 60 s)
00:21:34 debug I2CP: F-9: datagram3 from dcnvw5mt…gexq: bound                  (7, C)
```

| # | Run 3 |
|---|---|
| 0 | no `inim.test.*` in either config |
| C0 | srv: 2 owners covered, 0 unknown, 0 refused; cli: 2 covered; S and S2 on both floodfills; three `keyring.set` ok; C → S, C → S2, T → S resolved (result 0, identity match); warm-up C↔S, T↔S both ways |
| 1, 2 | C's Datagram3 and Datagram2 delivered, status 4, `bound` |
| 3 | T's raw datagram delivered, status 4 |
| 4 | T's Datagram3 delivered, status 4, `bound` |
| 5, 6 | C's Datagram3 / Datagram2 claiming T: not delivered in 30 s each, status 4 at C, `key_mismatch` |
| 7 | C's next Datagram3 delivered, `bound` |
| 8 | on(S) = 1, on(S2) = 0; 6 per-datagram lines: 4 `bound` (C 3, T 1), 2 `key_mismatch`; report line `key_mismatch=1` |
| 9 | C → S2 with `fromhash` T delivered to S2's client, status 4, no F-9 line |
| V7 | `srv_store_hash` = first F-12 accept line (S) |

Run 1 already showed the same outcome for every step that reached S (1, 4,
5, 6, 7 and the control 9).

Checks on the delivered commit (fresh clone of the branch):

- `e1-selftest.sh`: ALL PASS (156);
- `e1-run.sh case1`: PASS, V7 ok, secret scan clean (shared stand files
  unchanged for the other modes);
- `ci-evidence.sh` with `PUSH=0` on run 3's directory and a build log of the
  fresh-checkout build: V1 (12/12), V2 (ten markers), V3, V4, V5 (with
  `InimDatagram.cpp`), V7 and V8 (`dg1` markers) ok. V6 needs the CI steps'
  own marker lines, which a local build log does not have.

Not run locally: the whole 25-mode suite; the CI run of record did it (25/25 above).

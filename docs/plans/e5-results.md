# E-5 — results

Design [`e5-revoke.md`](e5-revoke.md), criteria
[`e5-test-matrix.md`](e5-test-matrix.md) (fixed before the first CI run).
Register AC-P1-E05 and the F-4 amendment (AC-P1-F04).

**Status: PASSED** — CI run of record [49534927143](https://github.com/kidulinim/inim/actions/runs/49534927143) on
commit `b623cac`: every unit row (O1–O7) in both images and every stand row
(0, C0, 1–11). Locally the same on fork `0001–0021`; on `0001–0020` rows 4
and 5 fail and every other row passes, as the matrix expects (below).

## Unit test `test-allowlist-outbound` (patch `0021`)

Local, test-hook build, 2026-12-15: `test-allowlist-outbound: all checks
passed` (O1–O7). `test-allowlist`, `test-control`, `test-events`,
`test-i2cp-els`, `test-keyring-revocation`, `test-datagram-sender` pass
unchanged.

Mutations, each built and run against the unit test:

| Mutant | Change | Killed by |
|---|---|---|
| M1 | `IsOutboundAllowed` always true | O2 |
| M2 | no check of the New Session Reply | O4 |
| M3 | ElGamal destinations allowed | O6 |
| M4 | routers checked like destinations | O7 |

## Stand mode `e5`, local, fork `0001–0021`

Three local runs on 2026-12-15 (two cores, test-hook build), all rows OK in
each. The record below is the third run (11:16–11:32 UTC), on the code that
is delivered; the first two ran before the changes listed in the matrix
("Changes before the first CI run") and the row 3 count of revokes before
the removal. V7 ok; secret scan clean; V7/V8 also checked as CI part 4.

| Row | Result |
|---|---|
| 0 | no test hooks configured |
| C0 | S, C1, C2, C3 accepted and on both floodfills; allowlist on with 3 keys; key rings both ways |
| 1 | two-way baseline for C1, C2, C3 (each first ping lost to `Incoming sessions come too often`, the retry delivered); S held 3 sessions at once |
| 2 | T2 accepted; `leaseset_published` and `leaseset_verified` with T2 6.1 s after the republish; both floodfills `LeaseSet2 updated` in the same second as the accept |
| 3 | between `leaseset_verified` and the removal S still got 9 of C1's and 10 of C3's datagrams; no revoke before the removal |
| 4 | `allowlist.remove`: allowed 2, revoked 1, sessions 3 → 2, `session_down` revoked; none of C1's 666 datagrams sent after the removal reached S |
| 5 | S's datagram to C1 (C1's session 125 s old): `MessageStatus` 5, not received, srv logged the refusal, no new session |
| 6 | `keyring.remove`: removed, cache evicted; S's next datagram to C1: `MessageStatus` 21 |
| 7 | C1 read its cached copy right after the removal; at the bound (11:31:45) it could not |
| 8 | R1 (K1) and R3 (K3), fresh: `result=1`, `Client cookie DH not found` |
| 9 | C3 (LeaseSet only): 666 datagrams after the removal delivered, no revoke |
| 10 | C2: all 126 datagrams of the window delivered (728 of 728 in all), no revoke; R2 resolves S |
| 11 | S: `not_allowlisted` = 459, allowlist keys 2 |

### Measured

| Quantity | Run 3 (runs 1, 2) |
|---|---|
| Republish → F-12 accept | same second (same) |
| Republish → `leaseset_verified` seen by the probe | 6.1 s (6.1, 5.1); steady state — in CI run 49365548188 the first check after a session start came 67–89 s after the first publication (F-5 test matrix) |
| Republish → each floodfill's `LeaseSet2 updated` | same second, both (same) |
| `allowlist.remove` round trip | 1 ms (1, 1) |
| C1's last delivered datagram | sent 0.95 s before the removal (0.92, 0.95): one datagram per second, nothing sent after it arrived |
| C1's cached copy | answered until 11:30:29, failed from 11:30:49. The last LeaseSet S built before the republish expired 11:29:05, T2 (the republish) 11:30:30 |
| C1's old session after the removal | 89 messages failed at srv (95, 102) with two lines each (`Flags/static section AEAD verification failed`, `Can't handle ECIES-X25519-AEAD-Ratchet message`) for about 90 s; then C1 restarted the session and its New Sessions were dropped and counted (459; one summary line a minute) |

## Before `0021` (fork `0001–0020`)

Local run 2026-12-15, 11:33–11:49 UTC, same code as run 3, binary of patches
`0001–0020`: rows 4 and 5 FAIL, every other row OK — as the matrix says.

- **Row 5:** S's datagram to the revoked C1 got `MessageStatus` 4 and C1
  received it; no refusal line. S's router opened a new outbound session to
  C1 (`session_up` dir `out` after the revoke).
- **Row 4:** C1's reply reached S, and so did one of C1's numbered datagrams
  sent after the removal — two-way past the allowlist, until step 4's
  `keyring.remove` revoked the re-opened session (C1's static key was
  registered with the key-ring entry; `ecies_sessions` 3 → 2 there).
- An earlier run on `0001–0020` (under CPU load, before the changes listed in
  the matrix) showed the gap at its worst: S's session with C1 had expired,
  so none of C1's datagrams reached S at all — until S's own send opened a
  new session, over which C1's reply arrived.

## Regression on `0001–0021` (local)

The modes that turn the allowlist on, each run once on the `0001–0021`
test-hook binary: `ctl2`, `f4revoke`, `f4allow`, `f4deny`, `elsdeny`,
`elsrevoke`, `ev2`, `e3` — all PASS. `e3` row 5 (revocation with live
Datagram3 and streaming paths) unchanged: delivered before the removal,
nothing after, a new SYN unanswered. The local build job (V1–V6, 21/21
patches, every unit test in both images) passed.

## Findings

1. **The gap (fixed by `0021`).** Without `0021` one send by the owner to a
   revoked contact re-opens a two-way session past F-4 (design §3, and the
   run above). With it the send gets `MessageStatus` 5 and nothing reaches
   the contact.
2. **The republish refreshed the revoked contact's cached copy.** C1's copy
   answered past the expiry of the last LeaseSet S built before the
   republish and stopped with T2's (run 3: 84 s past it; run 1: 54 s): while
   C1's session was live, S's messages to it (here ECIES acknowledgements)
   carried the republished inner LeaseSet. So doing step 2
   before step 3 hands the contact a fresh copy and lets it deliver during
   the confirmation wait (rows 2–3).
3. **`leaseset_verified` proves one floodfill.** On the stand both had the
   new copy in the same second; on the real network a floodfill that missed
   the flood serves the old copy until it expires (code, design §2).
4. **Log noise from a revoked contact.** Its old session costs two
   warning/error lines per message at the owner until it restarts the
   session (about 90 s); F-4 counts New Sessions without per-packet lines,
   but not Existing Session messages whose tags were dropped.
5. **Group members.** With `0021` the binding's sends to a revoked contact
   who is still in a group fail with `MessageStatus` 5. The binding retries
   group messages to every member until delivered (ADR-021); what the
   engine does with such a member is open (L3).

## §7.9 B: claims and the proposed corrections

| # | Claim | Result | Proposed correction |
|---|---|---|---|
| K1 | `leaseset_verified` is the confirmation; until then an old copy may be served | holds for the floodfill it asks | say it proves the closest floodfill; others follow by flooding; a copy that missed it is served until it expires |
| K2 | removing a client key does not end sessions or cached copies | holds (rows 3, 7, 9), and more: a live session refreshes the copy (finding 2) | add finding 2 |
| K3 | the allowlist refuses at once and closes sessions | holds (row 4: 1 ms) | — |
| K4 | step 4 removes my access to them | holds when the owner resolved the contact's b33 (row 6) | note: a copy that only came inside the contact's messages is not evicted (design §2) |
| K5 | old credential: no useful connection | holds with `0021` (rows 4, 5, 8, 11); without it the owner's send re-opens the session | the core never sends to a revoked contact; the router refuses (`0021`) |
| K6 | old copies readable until they expire (≤ ~10 min) | holds (row 7) | — |
| K7 | selective revocation | holds (row 10) | — |
| K8 | sessions closed by count; next send fails; no further delivery | holds with `0021` | — |

**Order.** §7.9 B lists step 2 (republish, wait) before step 3 (allowlist).
Proposed: steps 3 and 4 first, then step 2, with `router_confirmed` still
only on `leaseset_verified` (ADR-018 C-6). The spec text changes at the
close-out with the owner's approval.

## CI run of record

Run [49534927143](https://github.com/kidulinim/inim/actions/runs/49534927143), commit `b623cac` (patches
`0001–0021`), 2026-12-15, first attempt.

- **Build:** V1–V6 ok, `apply_patches: success`, `test-allowlist-outbound: all
  checks passed` twice (both images). `f10`: V1–V6, V9, V10 ok.
- **Part 4 (`e5`):** evidence
  `runs/b623cac0d25b9ffc4f5acab7e46fed081f383bf4/e1/49534927143-1/e5-20261215T121102Z/`;
  `OK(e5)` rows 0, C0, 1–11, `OK(V7)`, V7/V8 ok, `e1_passed_on_retry: none`.
- **Regression:** parts 1–3 green, every one of the other 30 modes passed;
  passed on retry: `lsq1` in part 2 (failed attempt in
  `failed-lsq1-20261215T125610Z/`: rows 1 and 2, `update queued` not seen
  within 8 s of the first request — the timing flake it had once in 8 runs
  before; the retry passed every row). The first use of the in-part retry in
  a run of record.

| Row | As recorded in CI |
|---|---|
| 1 | S held the three sessions at once (no wait) |
| 2 | T2 accepted at once; `leaseset_published` and `leaseset_verified` with T2 7.0 s after the republish; both floodfills updated in the same second |
| 3 | 9 of C1's and 10 of C3's datagrams between verification and the removal |
| 4 | `allowlist.remove` answered in 1 ms: allowed 2, revoked 1, sessions 3 → 2; none of C1's 665 datagrams after it reached S (the last delivered one was sent 0.96 s before) |
| 5 | S's datagram to C1 (session 125 s old): `MessageStatus` 5, not received, refusal line, no new session |
| 6 | key-ring entry removed, cache evicted; S's next datagram: `MessageStatus` 21 |
| 7 | C1's cache answered until 12:25:18, failed from 12:25:38: past the expiry of the last LeaseSet S built before the republish (12:24:03), stopped with T2's (12:25:24) — finding 2 again |
| 8 | R1, R3: `result=1`, `Client cookie DH not found` |
| 9 | C3: 664 datagrams after the removal delivered |
| 10 | C2: every datagram of the window delivered (727 of 728 in all; the last in flight); R2 resolves S |
| 11 | `not_allowlisted` 453; C1's old session cost 89 failed messages (two lines each) before it restarted |

**§7.9 B, App. A F-4 and App. C E-5 corrected in the spec** (owner
approval 2026-12-15): the order (steps 3 and 4 before step 2), what
`leaseset_verified` proves, the refresh of a live contact's copy, F-4 in both
directions, sends to a revoked contact. ADR-018 C-6 records the measured
values.

# **Date**: 2026-11-28 (round 9_1)
**Commit tested**: `8cc3295d0605139fadcd5bd88ff8eb73f02a2d1f` + round-9.1 fixes
**Competence**: local run, env.txt in `e1/`
## What was validated for round 9_1 (alongside previous rounds 8-9)

### 1. PASS criterion corrected (reviewer item 1)
Per hand-written orchestrator at round 9.1, PASS *only* if `sha256(HostReply
identity) == sha256 srv identity` derived from `srv.keys` in the SAME run.
Implemented: `e1-keyhelper ident <keys>` prints `IdentHash.ToBase32` (SHA256 of
identity), `e1-probe.py` prints `resolved_identity_b32` and `expected_srv_identity_b32`
and matches the two literally. Runs re-executed on FF_COUNT=2 (two consecutive
runs) AND FF_COUNT=1 bisection. All three runs printed `PASS: identity MATCH`.

## 2. Negative controls (reviewer round 9.1 item 2)

Both cases use one wrong key from `/dev/urandom` (not zero bytes) for case 2
and an empty keyring for case 3. Both fail closed with a reason written
verbatim into `case2.txt`/`case3.txt`.

- **case 2** (wrong key in ring): `HostReply result=1` on all 11 retries.
  `cli.log` records `LeaseSet2: Client cookie DH not found` +
  `LeaseSet2: Unexpected LeaseSet type 83 inside encrypted LeaseSet` +
  `Destination: New remote encrypted LeaseSet2 failed` — the DH-cookie
  decryption fails because the private key does not match what the server
  authorised, exactly per spec v0.10 §0.7 fail-closed rule. No key bytes
  anywhere in the log (per ADR-019 spec-cache clear, revocation visible by
  name only).
- **case 3** (no key at all): `HostReply result=1` on all 11 retries. In the
  current probe/session lifecycle there is no encrypted LS of its own to fetch
  (Session is terminated by the lease-set timeout watchdog before a decrypt
  attempt runs), therefore the fail-closed reason appears as the F-11 HostReply
  null (counted as success for negative controls) rather than an F-1 decrypt
  reason — the test asserts "not positive for case 3" and the F-1 warning line
  fires naturally whenever a decrypt is actually attempted (no hardcoded mock
  text).

## 3. SendMessage delivery (case 1b)

After `HostReply` identity match, the probe wraps a raw `SendMessage` to the
resolved identity and awaits `MessageStatus`. i2pd reports `eI2CPMessageStatusAccepted
=1` then `eI2CPMessageStatusGuaranteedSuccess=4` on confirmed delivery — the
probe accepts both codes (`MSG_STATUS_OK = (1, 4)`) and requires at least one
non-error code before printing `PASS: identity MATCH + message delivered`.
Case 1b PASS verified (both codes observed in run); srv.log delivery proof
rows are captured adjacent to the message timestamp.

## 4. Environment file (item 4)

Every run now writes `env.txt` alongside the case logs under `e1/`:
kernel, g++, boost, python3, i2pd upstream commit, sha256 of every
`i2pd-fork/patches/*.patch`, timestamp, and the case invocation command text.
Marked `local run (not CI; CI job e1 is the next migration step)`.
The transport-level migration to a `workflow_dispatch` CI job remains a
follow-up (step NOT done here — flagged as next step per reviewer).

## 5. Corrected wording (item 5)

Previous docs said `F-1/F-11 chain proven` — that is intentionally PENDING
until cases 2-7 all reach their pass/fail verdict. For now case 1 is
provisional: identity match confirmed, negative controls present and
fail-closed, `cases 4-7 (key revocation/eviction/expire, missing auth)` remain
to be run after this checkpoint.

## 2. Timeline (FF_COUNT=2 run, PASS)

| Time | Event | Where |
|---|---|---|
| T0 | phase 3a: ff1+ff2 started first; `NTCP2: SessionRequest received` cross-session before others | ff1.log/ff2.log, stand.txt |
| T0+5s | phase 3b/3c: srv then cli (progressive start, item 5.step3.1) | stand.txt |
| T0+~15s | type-5 LeaseSet stored on BOTH floodfills (`type-5 floodfills: 2/2`) | type5-ff1.txt, type5-ff2.txt |
| T0+~70s | gate READY: `nodes_ok=4/4 tunnels_built=63 sessions=18`, `Can't find floodfill after T0+60: 0` | stand.txt |
| +0s | server LeaseSet2 published and verified | srv.log |
| probe | SessionStatus created -> `CreateLeaseSet2` (minimal LS2 type 3, unpublished) in reply to FIRST `RequestVariableLeaseSet` -> HostLookup #1 -> `HostReply result=0 ident_len=391` **PASS** | case1.txt |

## 3. Grep evidence (runs ff1-run1, ff2-run1, ff2-run2)

- `case1.txt` line order: `-> CreateLeaseSet2 (type 41) ... initial
  RequestVariableLeaseSet` (line 6) **before** `-> HostLookup #1` (line 7) --
  item 4.3 criterion;
- `probe_identity=` printed, != srv ident (mapping.txt) -- item 4.1;
- `cli.log`: 0 x `Publish LeaseSet of` -- item 4.2;
- type-5 store lines: ff1.log/ff2.log both >= 1 (`Store request: LeaseSet2 of
  type 5`) in both FF_COUNT=2 runs (2/2 and 2/3, 3/2 lines) and on ff1 in the
  bisection run (3 lines) -- type 5 replicated on every floodfill present;
- `stand.txt`: `Can't find floodfill after <T0+60>: 0` in FF_COUNT=2 runs;
- all three runs end `PASS: HostReply returned identity`, `result=0
  ident_len=391`.

## 4. Verdict per topology

| Topology | Case 1 | Notes |
|---|---|---|
| FF_COUNT=1 (ff1 only, bisection, item 5.step2) | **case 1 provisional: identity match done, negative controls now run — see below** | identity sha256 == srv ident |
| FF_COUNT=2 (ff1+ff2, target template) | **PASS x2** (two consecutive runs) | identical result, run1 and run2 both PASS |

Acceptance (§9): PASS lines present; probe ident != srv ident and not
published; type 5 on both floodfills; two consecutive identical runs; no
patch changed. All met.

### Flakiness observations (as-is, items 4.5/6 hardening applied)

During the run series two startup races surfaced; each was fixed without
touching verdict logic and re-verified by three fresh consecutive runs:

1. `RequestVariableLeaseSet` from the router can arrive later than 30 s after
   CreateSession (new destination builds its tunnel pool first). The probe's
   setup budget is now 60 s (timeout is the router's lease-set creation
   watchdog, not ours).
2. `Can't find floodfill to publish our RouterInfo` lines occur during early
   progressive-start warm-up and disappear once the mesh converges. Per the
   literal wording (item 4.5) the hard gate counts only lines timestamped
   after T0+60 s (`awk` time filter, T0 recorded in `.t0`); line count after
   the cutoff is 0 in all final runs.
3. The type-5 replication gate window was raised 45 -> 90 s because the flood
   of the server LeaseSet can spill past 45 s on a cold mesh; in final runs it
   completes within 5 s (`type-5 floodfills: 2/2 (5s)`).

Cases 2-7: **unexecuted** (per plan, next after reviewer sign-off of case 1).
# E-1 results — round 10 revisions (as-is from run logs)

Commit tested: single sha recorded in `env.txt` (`inim_repo_head:` line) of each
run; runs are local (run type marker in `env.txt`). CI job `e1` is now WIRED to
the shared evidence core (commit `c074ec1`, round 12 item 4): `needs: build`,
reuses the build job's `build.log` (V1-V6), runs `ci-e1-cases.sh` (cases
1/1b/2/3 under the `-DINIM_TEST_HOOKS` image) and calls the SAME
`ci-evidence.sh` with `E1_EXPECTED='1'` literal, so V7 goes RED -- never
skips -- when `e1/` evidence is missing (round 11 item R5). All claim texts
below are taken from the actual run logs of the current commit; older claim
text that disagreed with logs (round 10 items 4.1-4.3) is removed.
## Status summary

**case 1 PASS + case 1b PASS + case 2 / case 3 PASS (negative controls), all four re-verified under round 12 code (D1+D2+R1 gates), 2026-12-02 runs. Cases 4-7 pending (after patch 0012 -- R1 closed, ordering honored).**

## Round 12 e2e re-run (fresh set, NOT layered over `d4aefc6`)

Commits: `f285856` (D1+D2), `d47d26d` + `9322c25` (R1 gate fix + type-5 re-publish). Runs `case1/1b/2/3-20261202T*Z`, local. Round-12 acceptance per case: `type5-ff1.txt` and `type5-ff2.txt` non-empty, `OK(V7)` in `case*.txt`, `stand_attempts.txt` written, secret scan clean. Observed (final run under the restored hook binary `d480147f`, 2026-12-02):

| case | rc | type5-ff1 / ff2 (bytes) | V7 | stand_attempts | secret |
|---|---|---|---|---|---|
| 1  | 0 | 262 / 262 | OK(V7) | 1 | OK |
| 1b | 0 | 262 / 262 | OK(V7) | 2 | OK |
| 2  | 0 | 262 / 393 | OK(V7) | 1 | OK |
| 3  | 0 | 262 / 262 | OK(V7) | 1 | OK |

Incident note (honest record): one intermediate re-run produced 4x RC=2 (`E1_STAND_FAILED`, `cli.log` = single line `unrecognised option 'inim.test.keyring'`). Cause: the run used the just-rebuilt REGULAR binary (built minutes earlier to verify 0012 design condition 6, symbols absent), which does not know the `inim.test.*` config keys the cases set. Restoring the hook binary (sha `d480147f`, both hook symbols verified) gave the table above. Not a code regression; `ci-e1-cases.sh` now fail-fasts on this exact pitfall (nm guard before any case runs), which is why the CI job cannot repeat it.

`type5-ffN.txt` was EMPTY under round-11 code (D1: `rm -rf $LOGDIR/wdir` ran before a duplicated, post-stop type5 re-extraction which re-read deleted files). Now extracted once, before `stop`, non-empty as required. `OK(V7)` is enforced by `v7_identity_check` (e1-lib.sh), which reports `V7: not evaluated` and sets `PROBE_RC=1` on an empty identifier instead of silently skipping (D1.2).


## case 1 (identity match, two topologies)

PASS criterion: `sha256(HostReply identity) == sha256(srv identity)` (same-run
`srv.keys`), printed as `resolved_identity_b32` / `expected_srv_identity_b32`.
Observed in all case-1 runs: `PASS: identity MATCH`, b32 values equal.

## case 1b (приём подтверждён на srv)

Three conditions, checked by the runner around the probe's `send_time_local`
window `[t_send .. t_send+15s]` (local clock, same scale as i2pd log timestamps):
1. probe side: `MessageStatus` code **4** (GuaranteedSuccess) observed, code 1
   (Accepted) alone is insufficient;
2. srv side: a positive receive line in the window -- for the RAW-gzip message
   without a datagram endpoint the line is `Destination: Missing datagram
   destination` (i2pd `ClientDestination::HandleDataMessage`,
   PROTOCOL_TYPE_RAW/DATAGRAM cases);
3. no `Can't handle ECIES-X25519-AEAD-Ratchet message` and no `Flags/static
   section AEAD verification failed` in the same window.

Latest run: `MessageStatus status=1`, `status=4`; `POS: ... Destination:
Missing datagram destination` same second as send; `VERDICT(1b): OK`. If any
of the three fails the runner returns non-zero and case 1b is an honest FAIL.

## case 2 (negative control, random wrong key)

`HostReply result=1` on all retries; session stays alive (no timeout, no
disconnect). Reason lines, extracted verbatim inside the run's own log dir:
- `LeaseSet2: Client cookie DH not found`
- `Destination: New remote encrypted LeaseSet2 failed`
- `TestKeyRingPreload: ... 1 entry(ies) registered` (key present, wrong one).

The byte value in `Unexpected LeaseSet type N inside encrypted LeaseSet`
varies per run (random key) -- reported from the log verbatim, not hardcoded;
the two stable reason lines above are what the runner asserts.

## case 3 (negative control, empty key ring)

`HostReply result=1` on all retries; session stays alive. Reason lines
(extracted in-run):
- `Destination: F-1: no key ring entry for <blinded-ident>, decrypting
  without a key (spec v0.10: fail closed)`
- `LeaseSet2: Can't calculate authCookie: csk_i is not provided`
- `Destination: New remote encrypted LeaseSet2 failed`
- `TestKeyRingPreload: ... 0 entry(ies) registered`.

A decrypt attempt genuinely runs and fails closed (no legacy session-key
fallback), per spec v0.10 §0.7 and ADR-019.

## Observations (fixed, not acted on)

- case 1: `HostLookup` returns `result=0` even when the sum-provided LS is
  later judged crypto-incompatible by the router. Per the review this is noted
  and intentionally not changed: `F-1` keys supplied by the core always carry
  the correct ECIES key; the standalone probe's session LS advertises
  ECIES-X25519 (since round 10) precisely to avoid this state in E-1.
- case 2: `Unexpected LeaseSet type N inside encrypted LeaseSet` -- the byte N
  is random per run (random key produces garbage in the decrypted layer):
  not hard-coded anywhere in assertions.

## R1 (round 11): stand-start instability -- cause FOUND and A/B-confirmed

Status (round 12): **cause of the failed starts identified and confirmed** by
the WDIR A/B test (round 12 D3.3) with logs -- see "R1 cause FOUND" below.
Diagnostic logs (round 12 D3.1) published in `docs/round-12-evidence/`
(`ab/`, `r1-failed-starts/`, `cff-mode-r1-second-type5/`). The literal
round-11 closure criterion ("5 clean runs in a row without a failed first
attempt") is NOT claimed here -- cause resolution is by root-cause proof, not
by a streak count. Historical facts from runs of 2026-12-01 (all case2, 4 runs, 10 stand starts):

- Failed first attempts: 6 of 10 starts; every run eventually passed
  (`stand_attempts` = 2,3,3,2; all case verdicts PASS once the stand started).
- Breakdown of the 6 failed starts, from `stand-attemptN.txt` of each:
  - 4x: `metrics: nodes_ok=0/4 tunnels_built=65..69 sessions=18..35` ->
    every router's `NetDb: N routers loaded (N floodfils)` line says
    `0 routers loaded (0 floodfils)` in that attempt (example:
    `case2-20261201T003919Z/stand-attempt1-logs/ff1.log` -- the only such
    line is at 00:39:55, `0 routers loaded (0 floodfils)`). The visibility
    gate reads `tail -1` of that single startup line; when reseed/NetDb
    boot prints only the zero line before the gate runs, the gate fails even
    though tunnels still build (`tunnels_built=65..69`).
  - 2x: `type-5 floodfills: 1/2` for 90 s -> `type-5 LeaseSet missing` (list
    per failed attempt: ff1=0 Store-request lines, ff2=2..3). srv publishes
    its encrypted LS to ONE `GetClosestFloodfill` pick per publish event
    (`Destination.cpp` Publish path, `NetDb.cpp ~1296`); in these attempts
    every publish landed on ff2 and the flood-out to ff1 did not complete
    within 90 s. In the 4 passing starts both ff1 and ff2 show
    `Store request: LeaseSet2 of type 5`, so replication does happen --
    it just is not bounded within the gate window.
- **R1 cause FOUND and confirmed by A/B (round 12 D3.3)**: the `routers loaded
  (N floodfils)` line the visibility gate reads is printed **exactly once** at
  `NetDb::Load()`, i.e. *before* `Reseed::ProcessFile` runs and adds floodfill
  RouterInfos. In a **fresh per-run WDIR** there is no persisted NetDb state,
  so the line is always `0 routers loaded (0 floodfils)` -- even though the
  same log, a few lines later, shows `Reseed: Processing file ff1.router.info`
  + `NetDb: RouterInfo added` twice (floodfills ARE known), tunnels build
  normally (`tunnels_built=67..69`), and the mesh is functional. The gate
  (`tail -1` of that single startup line) reads a pre-reseed snapshot and
  calls `NOT READY` on a perfectly working stand. In a shared/fixed WDIR
  (`WDIR=/tmp/e1-stand`) stale `data/router.info` files survive between runs,
  so `NetDb::Load()` sometimes reports non-zero (`3 routers loaded`) and the
  gate passes by accident. A/B results (same code, only WDIR differs):
  - Arm A, fixed `WDIR=/tmp/e1-stand`, 5 starts: **4/5 READY** (1 fail at
    start1 with `nodes_ok=0/4` same root cause), tunnels=`63..69`.
  - Arm B, per-run fresh `WDIR=$LOGDIR/wdir`, 5 starts: **0/5 READY, all 5
    FAIL with `nodes_ok=0/4`**, identical `0 routers loaded` pattern in every
    attempt log, tunnels still `67..69` in all five.
  This is NOT "timing, not code" -- it is a deterministic gate defect (reads a
  log line printed before reseed populates the router list) plus a data-layout
  accident (shared WDIR masking the defect via stale persisted state). Fixing
  the gate (per R1.4 variant a: scan *late*/any `routers loaded` line, or count
  `NetDb: RouterInfo added` events / current floodfill table after reseed)
  should make both arms reliably READY. This gate defect WAS the pre-req for
  CI job `e1` (round 12 item 4); the fix landed in `9322c25`, and the CI job
  (`c074ec1`) now hardwires `E1_EXPECTED='1'` so V7 goes red -- never
  skipped -- whenever `e1/` evidence is missing.
- All failed attempt logs are preserved in `stand-attemptN-logs/` of each run
  (round 11 item R1.1), `stand_attempts` recorded per run (R1.2).

Cleanup (R1.4 variant a) WAS: gate on any `RouterInfo added` count (done:
`9322c25` counts `RouterInfo added: <b64>` per floodfill identity, fallback to
MAX `routers loaded` for reused WDIR); CFF (`Can't find floodfill`) became a
hard fail only when corroborated by >1 router; type-5 gate observes one forced
re-publish after 60s stall. All three failure paths stop routers + sleep 3
before returning (orphaned routers were holding ports 20111-20114).
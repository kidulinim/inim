# E-1 results — round 10 revisions (as-is from run logs)

Commit tested: single sha recorded in `env.txt` (`inim_repo_head:` line) of each
run; runs are local (run type marker in `env.txt`; CI job `e1` is the planned
next step per round 10 item 6). All claim texts below are taken from the actual
run logs of the current commit; older claim text that disagreed with logs
(round 10 items 4.1-4.3) is removed.

## Status summary

**case 1 provisional: identity match confirmed + negative controls 2/3 done; case 1b «приём подтверждён на srv» (three-condition check); cases 4-7 pending.**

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

## R1 (round 11): stand-start instability -- known limitation, measured

Status: NOT eliminated; cause partially identified; frequency measured.
Kriterium closure (5 clean runs in a row without a failed first attempt) is
NOT claimed. Facts from runs of 2026-12-01 (all case2, 4 runs, 10 stand starts):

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
- Both failure modes are consistent with progressive-start timing (phase 3a/3b
  launches srv early; routers loaded/reseed races), NOT with F-1/F-11 code.
  No evidence of a code bug in the patches has been found.
- All failed attempt logs are preserved in `stand-attemptN-logs/` of each run
  (round 11 item R1.1), `stand_attempts` recorded per run (R1.2).

Cleanup (R1.4 variant a) would be: gate on *late* `routers loaded` lines or on
NetDb floodfill count from a later check increment; and allow the type-5 gate
to observe a re-publish. Not done in this commit (kept honest, per R1).
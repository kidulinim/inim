# Round-12 evidence package (published with the round-12 commits)

All artefacts here are the raw evidence behind `docs/plans/e1-results.md` claims.
Secret scan: `find . ( -name '*.keys' -o -name '*destkeys*' -o -name 'keyring*.json' )` = empty;
no `BEGIN PRIVATE`, no `github_pat_*`, raw wdir/ key material stripped (kept only
router/CLI logs). D1's `rm -rf wdir` runs at the very end of e1-run.sh for exactly
this reason -- a previously kept wdir/ with router keys was found here and deleted.

## mutation-a/ — D2 acceptance: mutation A turns selftest red
- `mutationA-selftest.txt` — selftest with `case1b_window_check` window start
  moved 5s BEFORE t_send: `FAIL: T16 positive at t_send-1s ...`,
  `FAIL: T17 positive at t_send-5s ...` (both expected rc=1, got 0), rest ok,
  `[selftest] SOME FAILURES`, exit 1 -- the boundary tests pin window
  `[t_send .. t_send+15s]` exactly (T18=t_send in, T19=t_send+15s in,
  T20=t_send+16s out).
- `clean-selftest.txt` — same run on restored code: `[selftest] ALL PASS (24)`,
  exit 0; `grep -c MUTATION e1-lib.sh` = 0 (restored from backup).

## ab/ — D3.3 A/B: 5 starts fixed `WDIR=/tmp/e1-stand` (arm A) vs 5 fresh per-run (arm B)
- `ab-summary.txt` — driver log: `RESULT arm=A start=1..5` (1 FAILED, 4 READY),
  `RESULT arm=B start=1..5` (all FAILED). Total: **arm A 4/5 READY, arm B 0/5**.
- `arm-A/startN/`, `arm-B/startN/` — per-start `stand.txt` (gate output),
  `metrics.txt` (nodes/tunnels), `routers-loaded.txt` (the exact `routers loaded`
  / `RouterInfo added` snapshots the gate reads), `ff1-head60.txt` (reseed
  diagnostics per round-12 D3.3, piece 3; first ~60 lines of ff1.log).
- Root cause confirmed by these logs: `routers loaded (N floodfils)` is printed
  ONCE in `NetDb::Load()` BEFORE `Reseed::ProcessFile` fills the router list.
  Every arm-B attempt log has `0 routers loaded (0 floodfils)` while
  `tunnels_built=65..69` and the mesh works; every arm-A pass has nonzero count
  picked up from the stale persisted `data/router.info` of the reused WDIR.
  NOT "timing, not code" -- deterministic gate-defect (snapshot printed before
  reseed) masked by data reuse.

## r1-failed-starts/ — the 6 failed stand attempts of the previous run set (D3.1)
4x `case2-20261201T*` runs (3 attempts each, `stand-attemptN.txt` +
`stand-attemptN-logs/`), kept for fact-checking the abort paths before the
gate + stop fixes.

## rc2-incident/ — the RC=2 re-run table entry (e1-results.md)
`cli*.log` = `unrecognised option 'inim.test.keyring'` -- the just-rebuilt
REGULAR binary (built to verify 0012 design condition 6, symbols absent,
sha256 3538c16c...) was mistakenly used for e2e. Hook binary restored:
**sha256 d480147f17c218304d9be8b3094046a0e23b18d33551945528b93e2adbec2a1e**
(`/tmp/i2pd-hook-build`, both `MaybeLoadTestKeyRing` +
`MaybeStartTestKeyRingRemove` nm-verified T). `ci-e1-cases.sh` fail-fasts on an
nm guard, so the CI job cannot repeat this.

## e2e/ — round-12 end-to-end under the hook binary (item 3.5 acceptance)
`case1/1b/2/3-20261202T16*-17*Z/` — fresh run dirs of the final public run:
`case*.txt` (incl. `OK(V7)`), `type5-ff1.txt`/`type5-ff2.txt` (non-empty),
`env.txt` (`stand_attempts: 1/2/1/1`, script sha256s, binary sha256),
`mapping.txt`, `ff*.log`, `srv.log`, `cli.log`, `stand.txt`.

## Type-5 re-publish (R1 second failure mode): gate cleanup with data
`e1-stand.sh` type-5 gate window is 240s with exactly ONE forced srv
re-publish (same destkeys -> identical LeaseSet id/hash on every floodfill),
triggered only after a 60s stall. This addresses the second observed failure
mode, documented in `cff-mode-r1-second-type5/` (run `case1-20261202T090610Z`):
`nodes_ok=4/4 tunnels_built=71` (mesh fully functional), but the srv-side
publish step fired `Can't find floodfill to publish our RouterInfo` 32x after
T0+60s (`stand-attempt1.txt`) and aborted the run with `E1_STAND_FAILED`
BEFORE the type-5 gate ever printed its numbers. The floodfill-side
`Store request: LeaseSet2 of type 5` logs in `attempt1-logs/ff*.log` show
3+3 lines -- this run stopped at the CFF gate (32x after T0+60s),
so no type5 fraction like `0/2` exists in this run and none is claimed here.
The run `e2e/*` now show 2-3 stores per floodfill on BOTH floodfills in every
case. `r1-failed-starts/` captures a COMPETING failure mode (nodes_ok=0/4,
routers-loaded gate defect, see `ab/`) and is kept labeled separately --
not collapsed into one "flaky" label.

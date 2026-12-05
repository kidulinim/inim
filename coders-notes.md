# Coder notes — current state

Short handoff for a new working session. Keep only the current state here; the
register (`docs/PROJECT-STATUS.md`) and the reports in `docs/plans/` are the
record.

## State (2026-12-05)

- Fork: patches 0001 (F-1), 0002 (F-11), 0003 (E-1 test hooks) on i2pd 2.61.0
  `635b013a`. Regular and `-DINIM_TEST_HOOKS` builds clean, unit tests pass.
- E-1: passed, all 10 modes ([results](docs/plans/e1-results.md)). The first CI
  run of this repository must be recorded in `e1-results.md` ("Evidence of
  record") and in the E-1 row of `docs/PROJECT-STATUS.md`.
- Next: F-4 (patch 0004) per `docs/plans/f4-interception-point.md` and
  `docs/plans/f4-test-matrix.md`; the E-1 stand is the test bed.

## Working rules

- Before every push that touches `i2pd-fork/`: clean `git status`, nothing
  outside the tree that the code depends on; `bash i2pd-fork/scripts/e1-selftest.sh`
  and at least `e1-run.sh case1` on a fresh checkout of the commit being pushed;
  name that SHA in the report.
- A status change updates the register row, its tallies and the README
  dashboard in the same commit.
- Criteria for a new experiment go into its matrix before the first run and are
  not revised after it.

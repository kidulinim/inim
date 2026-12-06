# Coder notes — current state

Short handoff for a new working session. Keep only the current state here; the
register (`docs/PROJECT-STATUS.md`) and the reports in `docs/plans/` are the
record.

## State (2026-12-06)

- Fork: patches 0001 (F-1), 0002 (F-11), 0003 (E-1 test hooks), 0004 (F-4
  allowlist), 0005 (F-4 test hook) on i2pd 2.61.0 `635b013a`. Regular and
  `-DINIM_TEST_HOOKS` builds clean, three unit tests pass.
- E-1: passed, CI run of record 47624809544 ([results](docs/plans/e1-results.md)).
- F-4: implemented; local unit test and stand modes pass
  ([results](docs/plans/f4-results.md)). Next: the CI run of record (13 modes),
  then record it in `f4-results.md`, the F-4 register row (→ COMPLETE), the
  tallies and the README dashboard in one commit.
- After F-4: ADR-018, then F-5/F-8 and E-2…E-10 per the Phase 1 plan.

## Working rules

- Before every push that touches `i2pd-fork/`: clean `git status`, nothing
  outside the tree that the code depends on; `bash i2pd-fork/scripts/e1-selftest.sh`
  and at least `e1-run.sh case1` on a fresh checkout of the commit being pushed;
  name that SHA in the report.
- A status change updates the register row, its tallies and the README
  dashboard in the same commit.
- Criteria for a new experiment go into its matrix before the first run and are
  not revised after it.
- Pipes into `grep -q` under `set -o pipefail` are order-dependent (the writer
  gets SIGPIPE when grep exits early): write the producer's output to a file
  first and grep the file.

# Coder notes — current state

Short handoff for a new working session. Keep only the current state here; the
register (`docs/PROJECT-STATUS.md`) and the reports in `docs/plans/` are the
record.

## State (2026-12-07)

- Fork: patches 0001 (F-1), 0002 (F-11), 0003 (E-1 test hooks), 0004 (F-4
  allowlist), 0005 (F-4 test hook), 0006 (F-4 options for I2CP sessions),
  0007 (F-12, ADR-018) on i2pd 2.61.0 `635b013a`. Regular and
  `-DINIM_TEST_HOOKS` builds clean, four unit tests pass.
- E-1: passed, CI run of record 47624809544 ([results](docs/plans/e1-results.md)).
- F-4: passed, CI run of record 47668564077 ([results](docs/plans/f4-results.md)).
- ADR-018 (proposed: the core builds the Encrypted LeaseSet over I2CP): router
  side implemented, unit test and the four `els*` stand modes pass locally
  ([results](docs/plans/adr018-results.md)). Next: the CI run of record (17
  modes), recorded in `adr018-results.md`, the F-12 and G02 register rows, the
  tallies and the README dashboard in one commit; ADR status → accepted after
  the owner's approval.
- After ADR-018: F-5/F-8 (incl. `leaseset_verified` and the type-5 publish
  verification fix), then E-2…E-10.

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
- A stand mode must run the path the product uses. INIM's Destination is an
  I2CP session; a server tunnel (`ClientDestination`) is a different code path
  (F-4 options were read only there, ADR-018 fact 5). New router features get
  an I2CP-owner mode (`els*` style).
- i2pd refuses a second I2CP session for the same Destination ("Create session
  duplicate address"): destroy the first before creating the second.
- Near UTC midnight an Encrypted LeaseSet cannot be found for about a minute:
  floodfills drop it with less than 51 s left, and its expiry is capped at
  midnight. Stand modes do not start in [23:45:00, 00:00:30) UTC
  (`midnight_guard_wait`).
- The router may ask for a LeaseSet twice within one second; every answer
  needs a newer `published` (ADR-018 C-3).

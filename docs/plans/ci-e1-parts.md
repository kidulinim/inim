# CI: the `e1` job in three parts

Owner decision of 2026-12-14. The stand modes of the CI job `e1` ran one after
another on one runner: 29 modes took 132 minutes in run 49229625256, close to
the job limit of 165 minutes, and every further Phase 1 experiment (E-5, E-7,
E-9) adds modes. The job is now a matrix of three parts that run in parallel;
a whole workflow run takes about an hour instead of about 2 h 20 min.

## Parts

`i2pd-fork/scripts/e1-parts.txt` is the only list of the modes: one line per
part, the modes in the order they run. Every mode is in exactly one part
(`e1-selftest.sh` checks it, and that `ci-evidence.sh` has V8 markers for
every mode). Minutes are from run 49229625256; `apb` is new.

| Part | Modes | Minutes |
|---|---|---|
| 1 | E-1 cases: case1, case1b, case2, case3, case4, case5, case4nc, case5nc, case6 | ≈ 47 |
| 2 | Fork features: case7, f4allow, f4deny, f4revoke, els1, els2, elsdeny, elsrevoke, ctl1, ctl2, ev1, ev2, tr1, lsq1 | ≈ 47 |
| 3 | Experiments and Appendix B: e2, e4, e6, dg1, e3, e10, apb | ≈ 43 |

Each part is a whole `e1` job as before: it builds the test-hook image from
the pinned sources and the patch series itself (about 3 minutes), runs the
selftest and its modes. The modes do not share anything: each one generates
its own keys and materials and starts its own four routers.

A new mode goes into the part with the fewest minutes; when a part passes
about 60 minutes the parts are rebalanced (or a fourth part added) in the same
change.

## Evidence

Unchanged for a mode: `runs/<sha>/e1/<run id>-<attempt>/<mode>-<UTC>/`, so the
paths in the results documents keep their form. Each part writes its record as
`result-part<N>.txt` next to the mode directories (the three parts share the
directory), and its row in `STATUS.md` says `job=e1/part<N>`. V7 and V8 run per
part over the modes of that part only; V1–V6 over the build log as before.

`ci-e1-cases.sh` and `ci-evidence.sh` both read the part's modes from
`e1-parts.txt` (`E1_PART` set by the workflow); without `E1_PART`, locally, all
modes run and are checked.

## Re-running

The matrix does not cancel the other parts when one fails
(`fail-fast: false`). "Re-run failed jobs" runs only the red part; its evidence
goes to attempt 2 (`<run id>-2/`), with its own `result-part<N>.txt`. A run of
record is green when all three parts are green, in whichever attempt.

## Not changed

The `build` and `f10` jobs; the job's steps; the per-mode checks; the
harness-leak check after each mode.

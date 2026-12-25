# CI: the `e1` job in parts

Owner decision of 2026-12-14. The stand modes of the CI job `e1` ran one after
another on one runner: 29 modes took 132 minutes in run 49229625256, close to
the job limit of 165 minutes, and every further Phase 1 experiment (E-5, E-7,
E-9) adds modes. The job is now a matrix of parts that run in parallel (three
from 2026-12-14, four from 2026-12-15, five from 2026-12-16);
a whole workflow run takes about an hour instead of about 2 h 20 min.

## Parts

`i2pd-fork/scripts/e1-parts.txt` is the only list of the modes: one line per
part, the modes in the order they run. Every mode is in exactly one part
(`e1-selftest.sh` checks it, and that `ci-evidence.sh` has V8 markers for
every mode). Minutes are from the run of record 49882418809 (2026-12-16),
each with its build of about 3 minutes.

| Part | Modes | Minutes |
|---|---|---|
| 1 | E-1 cases: case1, case1b, case2, case3, case4, case5, case4nc, case5nc, case6 | 50 |
| 2 | Fork features: case7, f4allow, f4deny, f4revoke, els1, els2, elsdeny, elsrevoke, ctl1, ctl2, ev1, ev2, tr1, lsq1 | 54 (one `lsq1` retry) |
| 3 | Experiments and Appendix B: e2, e4, e6, dg1, e3, e10, apb | 46 |
| 4 | Later experiments: e5 (E-5, 2026-12-15), e7 (E-7, 2026-12-16; about 20 min locally) | 36 |
| 5 | E-9 part A: e9 (2026-12-16; about 4 min locally); since 2026-12-24 also nd1 (F-13) and nh1 (`0026`), about 4 and 6 min locally ([f13-netdb.md](f13-netdb.md)); hr1 (F-14, `0033` … `0035`, a network of its own with the two stock releases, 17 min; [f14-hidden-router.md](f14-hidden-router.md)); the job also builds the two stock i2pd releases the stand's floodfills run (pinned commits of 2.61.0 and 3.0.0.1; 3.0.x needs `libboost-json-dev` and `libboost-url-dev`, installed in that step) | 9, before nd1 and nh1 |

In run 49987462847 the parts took 49, 48, 83, 37 and 10 minutes: part 3
included a failed `e3` attempt of 36 minutes (its rows ran into their
timeouts) before the 5-minute retry. A part's limit is 120 minutes.

Each part is a whole `e1` job as before: it builds the test-hook image from
the pinned sources and the patch series itself (about 3 minutes), runs the
selftest and its modes. The modes do not share anything: each one generates
its own keys and materials and starts its own four routers.

A new mode goes into the part with the fewest minutes; when a part passes
about 60 minutes the parts are rebalanced (or a part added) in the same
change. Part 4 was added for `e5`: part 1 would have reached about 70
minutes. `e7` joined part 4 (36 minutes with `e5` in the run of record). Part 5 was added for
`e9`: it needs two more builds (the stock routers) that no other part needs,
and part 4 would have passed 60 minutes.

**Job limit: 120 minutes** (was 90 until 2026-12-15). Run 49414963486 started
at 23:10 UTC: the UTC-midnight guard held `dg1` for 28.5 minutes and `ev2` for
12.5 (`midnight_guard_wait_s` in their `env.txt`), so parts 2 and 3 took 62
and 75 minutes; without the waits ≈ 50 and 47. A part that starts near
midnight and also retries two modes would not fit in 90.

## Evidence

Unchanged for a mode: `runs/<sha>/e1/<run id>-<attempt>/<mode>-<UTC>/`, so the
paths in the results documents keep their form. Each part writes its record as
`result-part<N>.txt` next to the mode directories (the parts share the
directory), and its row in `STATUS.md` says `job=e1/part<N>`. V7 and V8 run per
part over the modes of that part only; V1–V6 over the build log as before.

`ci-e1-cases.sh` and `ci-evidence.sh` both read the part's modes from
`e1-parts.txt` (`E1_PART` set by the workflow); without `E1_PART`, locally, all
modes run and are checked.

## Retry inside a part

Owner decision of 2026-12-14, after CI run 49365548188: its three attempts
were red with a different single mode each time (ev1, f4deny, e3), and none of
the failures was in the code under test.

- **Why.** The stand's loopback tunnels lose a message now and then. Before
  run 49365548188 the evidence branch shows eight modes that each failed once
  in 8 to 24 runs (case5, e2, e6, els1, elsdeny, elsrevoke, lsq1, ev1). In
  run 49365548188: ev1 in attempts 1 and 3, e3 in attempts 1 and 2, f4deny
  in attempt 2. With 30 modes a green part by "Re-run failed jobs" was a
  matter of luck, and a re-run costs a whole part.
- **Rule.** `ci-e1-cases.sh` runs a failed mode once more, right away, in the
  same job. The failed attempt's log directory is renamed
  `failed-<mode>-<UTC>` and copied to the evidence next to the passing one.
  A mode that fails twice fails the part; there is no third run.
- **Limit.** At most two retries per part (`E1_RETRY_MAX`). A third failing
  mode in one part is not retried: that many is not a flake, and the part
  stays inside its 90-minute job limit (≈ 47 min + two modes).
- **Not retried.** A harness leak (stand routers alive after a mode) fails the
  part at once, as before.
- **Record.** `ci-evidence.sh` V8 accepts at most one `failed-<mode>-*`
  directory per mode of the part, with its `<mode>.txt`, and still requires
  exactly one passing run directory per mode. V7 skips the failed attempts
  (they may stop before naming `srv`); the key-material check covers them.
  The part's result file has the line `e1_passed_on_retry: <modes|none>`, and
  its `STATUS.md` row the note `passed_on_retry=<modes>`.
- **Close-out.** The modes that passed on retry are named in the close-out:
  in the results document being closed (its regression line, with the
  `failed-<mode>-<UTC>` directory) and in the audit log entry. A mode that
  needs a retry in two runs of record in a row is a finding to investigate,
  not a flake. First case: `lsq1`, rows 1–2, in runs of record 49534927143
  and 49882418809 — investigated 2026-12-17: the test's timing, not the
  router; new procedure for rows 1–2 by owner decision
  ([i2cp-ls-update.md](i2cp-ls-update.md)), first attempt PASS in the run
  of record 49987462847.

## Re-running

The matrix does not cancel the other parts when one fails
(`fail-fast: false`). "Re-run failed jobs" runs only the red part; its evidence
goes to attempt 2 (`<run id>-2/`), with its own `result-part<N>.txt`. A run of
record is green when all parts are green, in whichever attempt.

## Not changed

The `build` and `f10` jobs; the job's steps; the per-mode checks; the
harness-leak check after each mode. A run of record still needs every mode of
every part to pass: the retry changes how many tries a mode gets, not what it
must show.

# CI: the stand of `build-core` in parts

Owner decision of 2026-12-24: faster runs, provided nothing gets worse. The
job `p4-stand` ran every stand test one after another: about 80 minutes in run
51602249037 (2026-12-24), and WP4 patch D10.2 adds about 30. It
is now several parts side by side (three at first, four since P5.6), each on a runner of its own, like the job
`e1` ([ci-e1-parts.md](ci-e1-parts.md)).

## Parts

The parts of `crates/ci/p4-stand.sh` are its functions `part_<name>`. The
matrix in `.github/workflows/build-core.yml` is the only place that says which
job runs which (`P4_PARTS`).

| Job | Parts | Minutes on the stand (run 51602249037; `box`: local) |
|---|---|---|
| 1 | `wp1` (S1 … S11), `els` (W6, W7, the four `els*` modes), `wp4` (SD1 … SD11) | 4 + 12 + 19 |
| 2 | `wp3` (TS1 … TS23, TN1 … TN8), `wp5` (RD1 … RD9), `wp5b` (NE1 … NE9), `hidden` (HD1 … HD5; since F-14) | 19 + 7 + 9 + 17 (local) |
| 3 | `box` (SB1 … SB10), `wp6` (WE1 … WE13, WA1 … WA5; since WP6 patch 6a) | 29 + 11 |
| 4 | `gate` (GT1 … GT9, GF1 … GF3; since P5.6), `agent` (UA1 … UA8; Phase 6 patch P6.6) | 18 + 12 (local) |

Each job builds the router (3 minutes) and the tests (9 minutes) itself. So
about 50 minutes in place of about 110, and the longest job of the workflow is
`core` again (48 minutes in that run with the job `msrv` before it, 59 in run
51668638441 with the tests of P5.2): about an hour for the whole run.

A new part goes into the job with the fewest minutes; when a job passes about
60 minutes the parts are divided anew in the same change.

## Nothing gets worse

- **The same tests, the same order inside a part, the same limits.** The
  parts shared nothing before: each has its own stand, sockets, keys and
  profiles, and none started before the one ahead of it had stopped its
  routers. The functions hold the old code; `git diff -w` of that change shows
  only their heads and ends. One thing is different: when the first stand
  does not start, the other parts still run.
- **One verdict over the whole.** The job `p4-evidence` fetches the output of
  the jobs, `crates/ci/p4-collect.sh` puts it together as if one job had
  written it, and `p4-evidence.sh` checks P1 … P20. A part that did
  not run, was cancelled, or whose output is lost fails each of its checks: its
  rows are not there. Two parts that wrote the same file fail the run too. P4
  looks at the router of every part.
- **The same place.** `runs/<sha>/p4/<run id>-<attempt>/` with the same file
  names; only `p4-router.log.gz` and the build logs of the C++ helpers exist
  once per part (`…-part<N>…`), and `p4-run.txt` names the part above its lines.
- **No retry** of a test, as before (a stand start: two attempts).
- `fail-fast` is off: a red part does not cancel the others, and one run shows
  everything that is red.

It costs about a quarter more minutes of runners, for the builds.

Checked before the first run: the three jobs' parts on the stand, their output
put together: the same verdict and, in the record, the same files; and with a
part missing,
all missing, a router log missing or short of a patch, a row file written
twice, an exit code missing or a red job, the verdict is red.

## Locally

    P4_PARTS="box" I2PD=… I2PD_SRC=… bash crates/ci/p4-stand.sh

runs only that part; without `P4_PARTS` all of them run one after another.

## A patch runs before it is in `main`

Since the same day a patch is tried on a branch and comes to `main` green:

1. The coder applies it on a new branch `l3/<name>` made from `main` and
   pushes the branch. `build-core` starts by itself on `l3/**`, and
   `build-i2pd-fork` when the patch changes `i2pd-fork/` (since fork patch
   `0035`; before it was started by hand on that branch, and once it was
   forgotten).
2. Both records in `ci-evidence` say success: `main` is moved to that very
   commit (`git merge --ff-only`). The run is the run of record, since the
   commit is the same.
3. Red: `main` has not changed. The author mends the patch, the branch is
   deleted, and the new patch goes on a new branch.
4. `main` has moved meanwhile: the patch is rebased by its author and runs
   again. So the order of the patches is agreed before, one at a time.

An author runs locally what his change can touch, and leaves the whole to that
run. That is no weaker than before: what comes to `main` has passed the whole
set in CI, which was true only afterwards until now.

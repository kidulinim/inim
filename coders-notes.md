# Coder notes — current state

Short handoff for a new working session. Keep only the current state here; the
register (`docs/PROJECT-STATUS.md`) and the reports in `docs/plans/` are the
record.

## State (2026-12-26)

- **Where things stand:** [README](README.md) for the overview,
  [PROJECT-STATUS](docs/PROJECT-STATUS.md) for every criterion, who does what
  and the audit log. What was in this section before is in the audit log.
- **Fork:** i2pd-hardened 3.0.0.1-hardened2 with 28 patches, `0001` … `0033`
  without the five that are in the base ([UPSTREAM.md](i2pd-fork/UPSTREAM.md)).
- **A patch** goes to a new branch `l3/<name>`. Its push starts `build-core`, and
  `real-net` on the branches named there. `build-i2pd-fork`, for a patch that
  touches `i2pd-fork/`, is started by hand on that branch. Green: `main` moves to the same commit
  (`git merge --ff-only`) and the branch is deleted. Red: `main` stays, a new
  patch comes on a new branch. No amend, rebase, squash or "Re-run".
- **Which patch comes when**: the first expert says (PROJECT-STATUS, "the queue").
- **A commit with documents only** goes to `main` without a run.
- **Apply** with `git am`, never with `--whitespace=fix`; compare
  `git rev-parse HEAD^{tree}` with the tree in the message.
- **Local stand:** never two stand modes at once on one machine: they share
  ports and `E1MAT`. A new e1 mode goes into `i2pd-fork/scripts/e1-parts.txt`
  and gets markers in `ci-evidence.sh`; `e1-selftest.sh` checks both.

## Working rules

- Parallel work: lanes and rules in `docs/PROJECT-STATUS.md` → "Parallel
  work". Fork patches (L1) are serial and numbered in merge order; a stand
  branch (L2) only adds its own blocks to shared stand files; the core (L3)
  stays in `crates/`. Update only your own register rows; the later commit
  recomputes tallies and the README dashboard.

- Before every push that touches `i2pd-fork/`: clean `git status`, nothing
  outside the tree that the code depends on; `bash i2pd-fork/scripts/e1-selftest.sh`
  and at least `e1-run.sh case1` on a fresh checkout of the commit being pushed;
  name that SHA in the report.
- A status change updates the register row, its tallies and the README
  dashboard (the **Completion** row and the audit date, as in the register's
  header) in the same commit.
- A close-out commit holds only the files it means to change: check
  `git status` and `git diff --cached --stat` before committing. Local run
  outputs (`e1-mat/`, `e1-summary.txt`, copies of `e1` logs) never go into the
  repository; CI evidence lives on the `ci-evidence` branch.
- A close-out is its own commit on top of the commit the run of record ran
  on. Never `--amend`, rebase or squash that commit after the run: it must be
  in `main` as it ran (register, "Lanes and rules", Evidence). Phase 3 broke
  this once (owner decision 2026-12-15): run 49467038526 ran on `daf2fa2`,
  the close-out was amended into it and `main` got `2b14dd8`; the tag
  `evidence/p3-daf2fa2` keeps `daf2fa2`. The D07 close-out (2026-12-16)
  moved Phase 3's run of record to run 49757417238 on `3f34c5d`, a commit in
  `main`; the Phase 3 close-out (AC-T-17, AC-T-22) moved it to run
  49811179607 on `7373a31`, which re-ran every row.
- `build-core` has a step `MLS interop vectors` (row X6, AC-T-22; since
  2026-12-16): `crates/ci/mls-vectors.sh` copies the OpenMLS checkout cargo
  fetched (never builds inside `CARGO_HOME`) and runs that revision's own
  RFC 9420 vector tests, about 5 min; its log is `mls-vectors.log` on the
  `ci-evidence` branch, validation C9 checks `X6 ALL OK n=15`.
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
- Since patch 0008 a router with `i2cp.enabled = true` starts only with
  `i2cp.unixsocket` or `i2cp.tcp = true`. The stand sets `i2cp.tcp = true` for
  every mode except `ctl*`.
- The `ctl*` modes connect as user `nobody` (S3): as root through `runuser`,
  otherwise through `sudo -n`. Without either the check fails, it never
  passes silently.
- F-9: a datagram the core sends is one gzip member with FLG = 0 (Python's
  `gzip.compress(data, mtime=0)` is), Datagram2 signed over the TARGET's
  ident hash. With `inim.requireDatagramSender` a Datagram3 is delivered only
  if the receiver holds the sender's LeaseSet (bundled with the sender's own
  messages, or resolved); the router never looks it up. `dg1` uses the E-4
  start window (no start in [23:20, 00:00:30) UTC).
- Never read a remote LeaseSet's key with `Encrypt (nullptr, key)`: that is
  valid only for X25519-based types. Use `i2p::data::GetRatchetStaticKey`
  (patch 0013); false means mismatch.
- Every exit of `e1-run.sh` after the stand start goes through
  `abort_case <tag>`: it keeps `<router>-<tag>.log` and stops the stand. A raw
  `exit` leaves ff1/ff2/srv/cli alive on ports 20111-20114, and every later
  mode dies at stand start with "Address already in use" (CI run 48497115929;
  Round 12 had the same leak inside `e1-stand.sh`). Two guards catch a new
  leak: `e1-run.sh` refuses to start on busy stand ports
  (`E1_STAND_PORTS_BUSY`), and `ci-e1-cases.sh` stops any router left after a
  mode and fails the job (`HARNESS LEAK`).
- After changing a fork header, `make clean` before building: the Makefile
  does not always rebuild objects in other directories, and a mixed build
  crashed at shutdown.
- F-10, embedded router (patch 0019): one router per process, started once;
  a test that needs a failed start runs it in a child process (`test-embed`
  N1, N5, N6). An idle asio `io_context` without a work guard returns from
  `run ()` and never runs a posted handler: any server that can have no
  pending accept needs `RunnableServiceWithWork`. A test of that must connect
  after an idle period, not right after the start (a race hid the bug once).
- Android build (`build-android.sh`): OpenSSL's Configure wants the NDK's own
  `clang` first in `PATH`; `Makefile.linux` recognizes clang only by a `CXX`
  starting with `clang` (the script's wrappers); `--exclude-libs,ALL` hides
  the API too (it is in an archive) — the version script does the hiding;
  Boost 1.89 needs `boost/asio/deadline_timer.hpp` included explicitly. A full
  build takes ~5 min on 2 cores; archives are cached in
  `~/.cache/inim-android-deps` and checked by SHA-256.
- In a workflow step with `set -o pipefail`, do not pipe a command into
  `head`: `head` exits after its lines and the writer can die of SIGPIPE
  (status 141, the step fails). It depends on timing, so it shows up rarely;
  use `sed -n 1p`, which reads all its input. `ar -r` never removes old
  members: after a build with other flags (hooks) rebuild from `make clean`,
  or a test can link stale objects (`test-stripped-surfaces` failed locally
  in such a mixed tree and passed in a clean build).

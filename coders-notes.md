# Coder notes — current state

Short handoff for a new working session. Keep only the current state here; the
register (`docs/PROJECT-STATUS.md`) and the reports in `docs/plans/` are the
record.

## State (2026-12-13)

- Fork: patches 0001 (F-1), 0002 (F-11), 0003 (E-1 test hooks), 0004 (F-4
  allowlist), 0005 (F-4 test hook), 0006 (F-4 options for I2CP sessions),
  0007 (F-12, ADR-018), 0008 (F-8, I2CP and control channel on Unix sockets),
  0009 (F-5, events), 0010 (E-1 test-only: reply path of `DatabaseLookup`),
  0011 (E-6 LeaseSet size limits), 0012 (F-9, Datagram2/3 sender check),
  0013 (hardening: LeaseSet static key only for X25519 key types),
  0014 (F-7: stripped surfaces), 0015 (F-8 amendment: start errors
  stop the router), 0016 (F-6: runtime transit policy), 0017 (I2CP: a
  LeaseSet update during the client's creation is queued, not lost),
  0018 (logger stop: no lost wakeup, no racing flush), 0019 (F-10: embedded
  router, C API `daemon/InimEmbed.h`, no listener, no exit on option errors)
  on i2pd 2.61.0 `635b013a`. Regular and `-DINIM_TEST_HOOKS` builds clean,
  fifteen unit tests pass.
- E-1: passed, CI run of record 47624809544 ([results](docs/plans/e1-results.md)).
- F-4: passed, CI run of record 47668564077 ([results](docs/plans/f4-results.md)).
- ADR-018 (accepted 2026-12-07 by the owner; the core builds the Encrypted
  LeaseSet over I2CP): passed, CI run of record 47778299808, 17/17 modes
  ([results](docs/plans/adr018-results.md)). Recorded in `adr018-results.md`,
  the F-12 and G02 register rows (COMPLETE), the tallies and the README
  dashboard in this commit.
- F-8: passed, CI run of record 47875968196, 19/19 modes
  ([results](docs/plans/f8-results.md)).
- F-5: passed, CI run of record 48239812765, 23/23 modes
  ([results](docs/plans/f5-results.md)); E-4 (L2, mode `e4`) rode the same run
  and passed, its branch `l2/e4-reply-path` is merged and deleted
  ([e4-results.md](docs/plans/e4-results.md)).
- E-6: passed, CI run of record 48338477670, 24/24 modes, capacity T ≤ 82
  (`e6_largest_verified_T=82 ls_len=3991`, [results](docs/plans/e6-results.md)).
  Branch `l2/e6-capacity` merged and deleted; the L1 proposal (LeaseSet size
  limits) landed as fork patch 0011 (CI run 48384100104).
- F-9: patch 0012 implemented (sender check `inim.requireDatagramSender`,
  `FindCachedLeaseSet`, I2CP payload limit), unit test `test-datagram-sender`,
  stand mode `dg1` (25 modes); local PASS, CI run 48447136011 PASS (25/25, `dg1` all criteria)
  ([results](docs/plans/f9-results.md)). Then E-3 (L2, probe helpers `dg_gzip`,
  `dg2`, `dg3`, `dg_send` in `e1-probe.py`), E-5, E-7 in parallel.
- F-9 + `0013` + e1 harness fix: CI run of record 48592462372 (25/25).
- F-7 + F-8 amendment (0015): passed, CI run of record 48783172815, 25/25 modes
  ([results](docs/plans/f7-results.md)); the same run verifies 0015 (F-8
  amendment, owner decision 2026-12-11). Then F-6 in L1, E-9 in L2.
- F-6 (0016): implemented (unit test `test-transit`, stand mode `tr1`). First
  CI run 48940194123 red: `e6` hit an upstream I2CP race (LeaseSet update
  dropped while the client creates one), fixed by 0017 with stand mode `lsq1`
  ([plan](docs/plans/i2cp-ls-update.md)); 27 modes. Second run 48956980581 red
  on `lsq1` row 3 only (criterion too strict; `e6` hit the race and passed
  through 0017); `lsq1` amended (row 3, zero-hop outbound), owner decision.
  Third run 48976767152 red in the build job: a router refusing to start
  hung in `Log::Stop ()` (upstream lost wakeup), fixed by 0018
  ([plan](docs/plans/log-stop.md)).
- F-6 run of record: [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875) (commit 9cc50cf) passed, 27/27 modes with tr1,
  lsq1, e6; AC-P1-F06 COMPLETE.
- F-10 (0019 + `build-android.sh` + `f10-repro-check.sh`): implemented; local:
  `test-embed` 73 checks in both images, mutations M1–M8 killed, Android
  library built and checked (A1–A8), Linux binary and Android library each
  built twice, identical; the `build` and `f10` job steps green locally,
  stand modes case1, ctl1, els1, dg1, lsq1, tr1 PASS
  ([results](docs/plans/f10-results.md)). CI job `f10` (V9, V10); run of
  record 49121345409, 27/27 modes.
- E-3 (stand mode `e3`, 28th mode; no router change): datagrams against
  streaming on the same stand; three local runs, rows 0–7 OK, decision rule
  met → ADR-002 A (datagram-first); run of record 49144302859, 28/28 modes,
  decision A (datagram-first) ([results](docs/plans/e3-results.md)). `e3` keeps srv's server tunnel
  (port 20191, the probe's TCP application) together with srv's I2CP.
- E-10 (stand mode `e10`, 29th mode; no router change; in the Phase 1 gate by
  owner decision 2026-12-14): datagram size; the frame size comes from
  `e10-decision.py` on the CI run of record: run 49229625256, frame size 6571 B (7 tunnel messages, 6751 B as Datagram3) ([results](docs/plans/e10-results.md)).
  Never run two stand modes at once on one machine: they share ports and
  `E1MAT` (a second `e1-run.sh` wipes the first one's materials).
- CI job `e1` in parts (three from 2026-12-14, four from 2026-12-15, owner decisions;
  [ci-e1-parts.md](docs/plans/ci-e1-parts.md)): the modes of each part are
  in `i2pd-fork/scripts/e1-parts.txt`, the only list (`ci-e1-cases.sh` and
  `ci-evidence.sh` read it with `E1_PART`; `e1-selftest.sh` checks every mode
  is in one part and has V8 markers). A new mode: add it to the part with the
  fewest minutes, plus its V8 `need=` line. Evidence paths of a mode are
  unchanged; each part writes `result-part<N>.txt`. A red part is re-run alone
  ("Re-run failed jobs"); its evidence then sits in `<run>-2/`.
- One retry of a failed mode inside its part (owner decision 2026-12-14,
  [ci-e1-parts.md](docs/plans/ci-e1-parts.md) "Retry inside a part"):
  `ci-e1-cases.sh` reruns a failed mode once, at most two modes per part
  (`E1_RETRY_MAX`); the failed attempt stays in the evidence as
  `failed-<mode>-<UTC>/`. V8 allows one such directory per mode and still
  needs one passing run per mode; the result file says
  `e1_passed_on_retry: <modes|none>`. The close-out names the modes that
  passed on retry (regression line of the results document being closed,
  audit log entry); a mode that needs a retry in two runs of record in a row
  is investigated. A harness leak is never retried.
- Appendix B (patch `0020`, stand mode `apb`, 30th mode, part 3): B-01 … B-07
  on two routers, CI run of record 49414963486 ([criteria](docs/plans/appendix-b-test-matrix.md)). The rows
  are decided by `apb-verdict.py` from the probe's `apb_*` facts and the
  logs; refused LeaseSets are handed over one at a time so each refusal line
  belongs to one session. A session that can publish its LeaseSet now needs
  `inim.requireClientAuthLeaseSet=true`: a new stand session that publishes
  must set it (client-only sessions use `i2cp.dontPublishLeaseSet=true`).
- E-5 (patch `0021`, stand mode `e5`, 31st mode, alone in part 4, about 20
  minutes; [design](docs/plans/e5-revoke.md),
  [criteria](docs/plans/e5-test-matrix.md)): the rows are decided by
  `e5-verdict.py` from the probe's `e5_*` facts. With `0021` an allowlist that
  is on works both ways: the router opens no session to a key that is not on
  it and drops a New Session Reply from one (`MessageStatus` 5 over I2CP). A
  stand mode that turns the allowlist on must add the peer's key before
  anything is sent to that peer.
- E-7 (stand mode `e7`, 32nd mode, part 4 after `e5`, about 20 minutes;
  [design](docs/plans/e7-restart.md), [criteria](docs/plans/e7-test-matrix.md)):
  the probe is the core and restarts it (closes its I2CP and control
  connections without DestroySession) and each router through
  `e1-stand.sh halt <router> term|kill` / `relaunch <router>` (the log is
  appended; the pid file is the router's). Rows by `e7-verdict.py` from the
  `e7_*` facts. A mode that stops a router must keep the owners' tunnels off
  it: `e7`'s owners use `explicitPeers` = the two floodfills (two hops). On
  four routers a restarted router is otherwise a hop of most tunnels; a
  router that saw it refuse a connection marks it unreachable for 480 s
  (`PEER_PROFILE_UNREACHABLE_INTERVAL`, local run 1), and after a data reset
  the others keep choosing its old identity (local run 2) — no tunnel for
  minutes. A send before the contact's b33 is resolved again makes the
  router look up the contact's plain identity hash at the floodfills (spec
  §7.10): after any restart the probe resolves first, then sends.
- F-13 (stand mode `nd1`) and `0026` (stand mode `nh1`), both in part 5 of the
  job `e1`, 35 modes now ([design and criteria](docs/plans/f13-netdb.md)).
- E-9 (stand mode `e9`, 33rd mode, in part 5; part B in the build job;
  [design](docs/plans/e9-traffic-audit.md), [criteria](docs/plans/e9-test-matrix.md)):
  `E1_STRACE_DIR` makes `e1-stand.sh` start every router under strace
  (network calls, appended per start; pid file = the router); `I2PD_<router>`
  gives one router another binary — `e9` runs ff1 on stock 2.61.0 and ff2 on
  stock 3.0.0.1, which part 5 builds (`E1_STOCK_FF1` / `E1_STOCK_FF2`).
  `e9-audit.py` classifies the calls (`selftest`: T168). Part B,
  `e9-coldstart.py`, needs root for its namespace (`sudo unshare --net
  --mount`) and takes about 4 minutes (the reseed gives up after 180 s).
  A new router option or listener must be added to `e9-audit.py`'s rules, or
  `e9` fails.
- Never edit `e1-run.sh`, `e1-stand.sh` or `e1-probe.py` while a local stand
  run uses them: bash reads a script as it runs, a run then fails with a
  syntax error halfway and leaves its routers alive. Run local modes from a
  copy of `i2pd-fork/`.
- A hang at process exit: attach gdb (`thread apply all bt`) to the hung
  process before killing it; `d3loop`-style loops over one scenario
  (dozens of runs) show rare hangs a single CI run cannot
- An I2CP session without an outbound tunnel folds all LeaseSet updates into
  one request (`PostCreateNewLeaseSet` re-arms its readiness timer); a stand
  check that needs separate updates gives the session a zero-hop outbound
  tunnel (`outbound.length=0`)
  ([results](docs/plans/f6-results.md)). Router-level control operations
  (`transit.*`, `router.*`) take no `dest` — a `dest` key is `bad_args`;
  destination operations still require it. `hello` lists twelve operations:
  a test that pins the list (test-control C1, test-transit T1) changes with
  every new operation.
- A stand check that needs build requests to reach one router must not rely
  on normal peer selection: after one decline the builder marks that peer bad
  for 5.5 min (`PEER_PROFILE_DECLINED_RECENTLY_INTERVAL`). `tr1` uses I2CP
  sessions with `explicitPeers` (no profile check, every hop is that router).
- `e1-parse-ri.py` is a diagnostic printer: it does not split the RouterInfo
  property mapping, so it never prints a usable `caps` line. For caps or the
  router hash in a check use `tr_ri` in `e1-probe.py`.
- On SIGINT a router with no transit tunnels finishes its graceful shutdown
  within a second and closes the control channel; the `transit` event
  (`reason` `router`) arrives only when transit tunnels keep it waiting.
- test-control C7 (F-8) race fixed in 0014 (seen once more locally on
  2026-12-11): the `hello` after a wrong-uid connect is sent best effort, the
  check is that the connection closes without data (25/25 under full CPU load).
- F-7 (0014): there is no shared local destination and no tunnels.conf in the
  regular image. Never add code that needs `GetSharedLocalDestination ()` (it
  returns null) or a client tunnel; stand-only needs go behind
  `INIM_TEST_HOOKS`, server tunnels only. An option for a stripped surface
  stops the router (exit 1) — keep `e1-stand.sh`'s `… = false` lines or drop
  them, never set one to true.
- `ThrowFatal` does nothing on Linux: an error reported only with it does not
  stop the router. For a refusal that must stop it, return false from
  `Daemon_Singleton::start` before NetDB (as F-7 and 0015 do). Since 0015 an
  I2CP or control-channel start error stops the router: a stand router whose
  socket path is taken or in a missing directory exits 1 — look for
  `INIM fork F-8:` in its log.
- After changing `filelist.mk` delete `libi2pdclient.a` (or `make clean`):
  `ar -r` never removes a member, so a dropped source stays in the archive.
- Floodfill lookups of a store hash are not all the client's: srv verifies
  its own publication with a lookup of the same hash. In stand checks, use
  `dblookup_requesters` (exact, by reply path, hooks build) when a lookup
  must not happen and when it must (case 5 and case 6). `dblookup_attributed`
  (by srv's schedule) is no longer used: it can give a client lookup to srv.
- A control-channel subscription is bound to the destination object: after an
  I2CP session is ended and created again, subscribe again.
- The router publishes only its current LeaseSet. If it asks for a new one
  before a republished version went out, that version is never stored; wait
  for `leaseset_verified` with `published` ≥ the version that matters
  (ADR-018 C-6).
- On the proot stand S3a (file layer, `nobody`) does not reproduce: the kernel
  sees a single real uid, so socket file permissions are not enforced at
  connect time. Not a code bug; decided by CI (owner verdict: Variant A).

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

# F-6 results — runtime transit policy

Design: [`f6-transit-policy.md`](f6-transit-policy.md). Criteria:
[`f6-test-matrix.md`](f6-test-matrix.md). Fork patch `0016` on `0001–0015`
(i2pd 2.61.0 `635b013a`).

## Evidence of record

Run of record: [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875) on commit `9cc50cf` (carries `0016`, `0017` and `0018`): `build` 7 min / `e1` 123 min; 27/27 modes PASS (including `tr1`, `lsq1`, `e6`), V1–V8 ok, 18 patches. Evidence: `runs/9cc50cf5bd88c7829f687633fa4b0f7b3fe6f28a/e1/48985755875-1/`; `test-transit: all checks passed (210 checks)` twice and `test-log-stop: all checks passed (3 checks)` twice, one per image; `f7-surface-check` 99 (regular) / 96 (hooks). In `tr1.txt`: `OK(tr1): 0:` … `10:`, `OK(tr1): srv.log: 3 policy changes applied …`; in `lsq1.txt`: `OK(lsq1): 0:` … `3:` (row 3: `further requests=2, new inbound tunnels …=2`, N ≤ M), `OK(lsq1): cli.log:` and PASS; in `e6.txt`: 2 leases at every point (T = 4 16 32 64 82) — the `0017` fix worked in CI.

## First CI run: 48940194123 (commit 3149158, red)

- build job: success, V1–V6 ok; `OK: 16 patch(es) applied`, `test-transit`
  in both images.
- e1 job: 25 of 26 modes passed, `tr1` among them; V8 FAIL because `e6`
  failed criteria 1 and 5: at every point `leases=1` and the LeaseSet 40 bytes
  short (`ls_len=831 expected=871` at T = 4).
- Cause: an upstream I2CP race, not F-6. srv's first inbound tunnel for the
  owner session came milliseconds before the second; the request to the
  client carried one lease and i2pd dropped the following updates
  (`I2CP: LeaseSet is being created` ×4 in srv.log at 08:08:00) without asking
  again. In the green runs both tunnels were ready before the request.
  Details and fix: [i2cp-ls-update.md](i2cp-ls-update.md), patch `0017`.
- Not rerun as is: the race would stay and hit later runs.

## Local verification (2026-12-12)

Ubuntu 24.04, GCC 13.3, 2 cores; both images built from `make clean`; the
16 patches applied with `git am` on a fresh checkout of the pinned commit give
the same tree as the working tree (`f4ee717d`), `git diff --check` clean.

### Level 1 — unit tests

| Image | Result |
|---|---|
| regular | 13/13 unit tests pass; `test-transit: all checks passed (210 checks)`; `test-control` C1 with twelve operations |
| `-DINIM_TEST_HOOKS` | 13/13 unit tests pass; `test-transit: all checks passed (210 checks)` |

`test-transit` takes about 12 s (the no-event checks wait up to 2.5 s each).

### Mutations

| # | Mutation | Result |
|---|---|---|
| M1 | `transit.set` does not apply `enabled` | killed (T3: `enabled` read back) |
| M2 | `transit.set` does not apply `share` | killed (T3) |
| M3 | `transit.set` does not apply `max_tunnels` | killed (T3) |
| M4 | range check of `share` removed | killed (T4: `share` 101 accepted) |
| M5 | no event after `transit.set` | killed (T5: the watcher reports the change as `router`) |
| M6 | watcher disabled | killed (T7: no event within 3 s) |
| M7 | congestion cap not recomputed after `transit.set` | killed on the stand: `tr1` rows 2 (response `congestion=low` with transit off) and 3 (`router.info` caps `X`, no `G`); all other rows passed |
| M8 | `accepted` counted for every record | killed on the stand: `tr1` rows 4 (transit off: accepted 16 → 18) and 7 (max 1: accepted 20 → 22); all other rows passed |

After the mutations the restored tree builds a binary byte-identical to the
one the stand runs used.

One code comment was added to `InimControl.cpp` after the stand runs; the
committed `0016` compiles to the same `.text`, `.rodata` and `.data` as the
binary the stand runs used (only debug line info and the build id differ).

### Level 2 — stand mode `tr1` (test-hook image with `0001–0016`)

PASS on the first stand start, 232 s, all eleven rows plus the srv.log check,
V7 and the secret scan:

| # | Seen |
|---|---|
| 0 | 12 operations; `transit.get`: enabled, share 100, max 25000, 13 transit tunnels, congestion low, accepted 13, declined 0; snapshot the same |
| 1 | P1 ready 26 s after opening; accepted 13 → 15, transit tunnels 15 |
| 2 | response enabled false, congestion `reject_all`; event seq 1, reason `control` |
| 3 | `router.info` caps `XG` |
| 4 | P2 opened with transit off: declined 0 → 2, accepted 15 → 15, P2 not ready |
| 5 | response share 50, congestion low; event seq 2; caps `X` |
| 6 | P2 ready 30 s after transit came back on; accepted 15 → 18 |
| 7 | 17 transit tunnels, max 1: response congestion `high`, event seq 3; P3: declined 2 → 4, accepted 18 → 18, P3 not ready |
| 8 | `share` 101 → `bad_args`; state unchanged (share 50, max 1) |
| 9 | 17 transit tunnels, SIGINT: event seq 4, reason `router`, enabled false, in the same second |
| 10 | seq 1, 2, 3, 4; reasons control, control, control, router |

srv.log: `Router: Transit policy: …` three times on the router's own thread,
`InimControl: transit policy changed (control)` three times and `(router)` once
on the control thread, `Graceful shutdown after 600 seconds` on the daemon
thread in the same second as the `router` event.

Two earlier local attempts of the same day did not count: one started the
stand with a wrong binary path (no router started), one had a probe defect —
it read the caps through `e1-parse-ri.py`, which does not split the property
mapping (rows 3 and 5 got no caps; all router-side rows passed). The probe now
parses `router.info` itself (`tr_ri`); no criterion changed.

### Regression on the stand (test-hook image with `0001–0016`)

| Mode | Result | Stand starts | Time |
|---|---|---|---|
| `ctl1` (F-8: control channel, key ring at run time) | PASS | 1 | 160 s |
| `ev1` (F-5: events, one seq per connection) | PASS | 1 | 196 s |
| `case1` (E-1) | PASS | 1 | 159 s |

The full set of 26 modes runs in CI.

### Found on the way

- A stand check that needs build requests to reach a given router cannot use
  normal peer selection: after one decline the builder treats that peer as bad
  for 5.5 min (`PEER_PROFILE_DECLINED_RECENTLY_INTERVAL`), so the decline rows
  would stall the accept rows. `tr1` uses sessions with `explicitPeers` = srv;
  explicit peers skip the profile check.
- On SIGINT with no transit tunnels the graceful shutdown ends within a second,
  before the 1 s watcher; the closed control channel is the signal then
  (design, §2.2). Row 9 therefore requires transit tunnels.
- Upstream data races on the transit settings (plain `bool`/`int` written by the
  signal handler or, in 2.61.0, by the web console and I2PControl; `std::list::size ()`
  read across threads): fixed in `0016`, listed in `i2pd-fork/UPSTREAM.md`.
- Spec §7.7 marks the mapping to `notransit`, `share` and
  `limits.transittunnels` [TV]: verified here (all three are what `transit.set`
  sets); the note can close at the next spec revision.

## Second CI run: 48956980581 (commit acc331e, red)

- build job: success, V1–V6 ok; `OK: 17 patch(es) applied`.
- e1 job: 26 of 27 modes passed, `tr1` and `e6` among them — and `e6` hit the
  upstream race again: S's first request carried 1 lease, `0017` asked again
  and S answered with 3 (srv.log: `update queued` ×2, `Queued LeaseSet update`
  ×1). The fix works in CI.
- V8 FAIL on `lsq1` row 3 alone: two further requests in 20 s where the row
  allowed one; cli.log shows two new inbound tunnels at that second, one
  request each — correct behaviour, a wrong criterion. A local rerun then
  showed a second flaw of `lsq1`'s setup (rows 1–2 can find nothing queued
  when the outbound tunnel comes last). Both are amended in
  [i2cp-ls-update.md](i2cp-ls-update.md) (owner decision required); F-6's
  criteria are untouched.

## Patch 0017 — local verification (2026-12-12)

Criteria: [i2cp-ls-update.md](i2cp-ls-update.md), fixed before the first run.

| Check | Result |
|---|---|
| `lsq1` with `0017` | PASS on the first stand start: first request 1 lease, held; `update queued` already logged; after the answer the second request came at once with 3 leases; no further request in 20 s, session up. The same picture as srv in run 48940194123, now repaired |
| MQ1 (upstream behaviour) | killed: rows 1, 2 (first request 2 leases, no second request although the pool had 3) |
| MQ2 (queued, not requested again) | killed: row 2 |
| Restored tree | builds a binary byte-identical to the one `lsq1` passed with |

Regression with `0001–0017` (test-hook image), modes whose owners now may
get a second request right after their answer:

| Mode | Result | Stand starts | Time |
|---|---|---|---|
| `e6` | PASS — the race occurred here too: S's first request carried 1 lease, `0017` asked again at once and S answered with 2; all five points 711 + 40·T with 2 leases, T = 82 verified | 1 | 266 s |
| `els1` | PASS | 1 | 170 s |
| `elsrevoke` | PASS | 1 | 206 s |
| `e2` | PASS | 1 | 251 s |
| `dg1` | PASS | 1 | 272 s |

Both images build with `0001–0017`; every unit test passes in both (the 13
of the CI list among them). The 17 patches applied with `git am` on a fresh
checkout of `635b013a` give the working tree (`cfec1b63`), `git diff --check`
clean. The full set of 27 modes runs in CI.

### `lsq1` after the amendment

| Run | Result |
|---|---|
| fix, 3 runs | PASS ×3, the same picture each time: first request 1 lease; `update queued` ×2 within 0.5 s; second request 0.0 s after the answer with 3 leases; no further request, session up |
| MQ1 (upstream behaviour) | killed: rows 1, 2 |
| MQ2 (queued, not requested again) | killed: row 2 |
| MQ3 (request after every installed LeaseSet: a loop) | killed: row 3 — 4592 further requests in 20 s against 2 new inbound tunnels |

All on the first stand start. `0017` itself is unchanged since run 48956980581.

## Third CI run: 48976767152 (commit 8a5b622, red in the build job)

- Fork patches the same 17 as in run 48956980581 (whose build job passed);
  the commit changed only the `lsq1` probe and docs.
- `f7-surface-check` (regular) D3 failed: the router refused to start as it
  should (F-8 line in stderr and log, before NetDB) and then never exited.
  98 of 99 checks passed; no stand run (e1 needs the build job).
- Cause: two upstream races in `Log::Stop ()` (lost wakeup; flush racing the
  logging thread), hit when the logger stops right after it starts. Locally
  the D3 scenario hung in 2 of 40 runs. Fix: fork patch `0018`
  ([log-stop.md](log-stop.md)).

## Patch 0018 — local verification (2026-12-12)

Details and criteria: [log-stop.md](log-stop.md). D3 scenario 100 runs:
0 hangs; `test-log-stop` in both images; mutations ML1, ML3 killed (ML2
explained there); all unit tests and both F-7 checks pass in both images;
18 patches applied fresh give the working tree (`11ae045a`).

Stand regression with `0001–0018` (test-hook image):

| Mode | Result | Stand starts | Time |
|---|---|---|---|
| `case1` | PASS | 1 | 161 s |
| `tr1` | PASS | 1 | 231 s |
| `lsq1` (amended) | PASS | 1 | 180 s |

The full set of 27 modes runs in CI.

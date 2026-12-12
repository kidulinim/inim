# F-6 results — runtime transit policy

Design: [`f6-transit-policy.md`](f6-transit-policy.md). Criteria:
[`f6-test-matrix.md`](f6-test-matrix.md). Fork patch `0016` on `0001–0015`
(i2pd 2.61.0 `635b013a`).

## Evidence of record

Pending: the CI run on the commit that carries `0016` (26 modes with `tr1`,
V1–V8; V2 needs `test-transit: all checks passed` twice, one per image).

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

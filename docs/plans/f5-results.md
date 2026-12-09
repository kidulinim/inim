# F-5 results — events over the control channel

**Verdict: PASSED.** Every criterion passes; the CI run of record is below.

- **Design:** [`f5-events.md`](f5-events.md).
- **Criteria:** [`f5-test-matrix.md`](f5-test-matrix.md), fixed before the first
  run. Criteria 3, 4, 5 and 8 of `ev1` were corrected before delivery: they
  named exact LeaseSet versions, and the router confirms only its current one
  (ADR-018 C-6: `published ≥`). The runs that showed it are below, the
  corrections in the matrix.

| Field | Value |
|---|---|
| i2pd base | 2.61.0, commit `635b013a612ff47278ef02acf8580a28e10e26c5` (pinned) |
| Fork patches | `i2pd-fork/patches/0001–0009`; F-5 = `0009`. Since 2026-12-09 also `0010` (E-1 test-only: reply path of `DatabaseLookup`, for the case-5 measurement; no F-5 code) |
| Unit tests | `tests/test-events` (E1–E6); `tests/test-control` C1 updated for eight operations; both builds |
| Stand | E-1 loopback network (netid 77). F-8 setup: I2CP and control channel on Unix sockets. `srv`'s Destination is an I2CP session (owner) that builds its Encrypted LeaseSet2; `cli` runs the client session |
| Runner | `ci-e1-cases.sh`, 21 modes: 10 E-1, 3 F-4, 4 ADR-018, 2 F-8, 2 F-5. Rule self-test `e1-selftest.sh`: 124 checks (unchanged). On `main` after the merge with E-2 and E-4: 23 modes (+ `e2`, `e4`), selftest 139; with the case-5 correction of 2026-12-09: 153 |
| Evidence | CI job `e1`; raw logs in the `ci-evidence` branch, `runs/<commit>/e1/<run-id>/<mode>-<time>/` |

## Evidence of record

| Run | Code | Result |
|---|---|---|
| CI [48239812765](https://github.com/kidulinim/inim/actions/runs/48239812765) (run of record) | `a43b8ef536bf89703a814a845c966fc5bce86913` | `success`. **23/23 modes PASS**, V1–V8 ok. `build` 7 min, `e1` 106 min (2026-12-09 05:56–07:49 UTC). Evidence: `runs/a43b8ef536bf89703a814a845c966fc5bce86913/e1/48239812765-1/`. |
| CI run [48097667452](https://github.com/kidulinim/inim/actions/runs/48097667452) (2026-12-08), not of record | `636e769f61b2eb1cfa62a89e9f88f058e780835c` (F-5 on top of E-2 and E-4, 23 modes) | `build` ok. `e1`: V1–V7 ok, **V8 FAIL**: 22 of 23 modes PASS, including `ev1`, `ev2`, `ctl1`, `ctl2`, `e2`, `e4`. `case5` failed its cache-hit check (`dblookup_growth = 1`). The lookup in the window was srv's own publish verification (16:18:33, `Published LeaseSet verified` in the same second), not the second resolve, which the cache answered at 16:18:31. This is a measurement fault of E-1 case 5 that predates F-5; about one run in ten is exposed to it. Fixed on 2026-12-09 by patch `0010` and exact attribution by reply path ([E-1 matrix note](e1-test-matrix.md#case-5--key-removed-while-a-leaseset-is-cached)). `case6` was moved to the same attribution: its old rule could fail a correct run. Selftest 153. Rerun needed |
| Local, emulated workflow (2026-12-08) | the F-5 commit | see "Full suite" below |

## Level 1 — unit test `test-events`

`test-events: all checks passed` (first run). The seven earlier fork tests
still pass, with `test-control` C1 updated for eight operations.

| # | Result |
|---|---|
| E1 | `session_up … out`, then `session_down` `terminated`, `revoked`, and `revoked` through `RemoveAllowedStaticKeys`; an unknown key gives nothing |
| E2 | First drop → `drops 1 0 0 0` at once; the next one in the interval gives nothing |
| E3 | Real Encrypted LeaseSets v1 and v2 (one second apart, same store hash): <br>– v2's own bytes → `verified` with v2's `published`; <br>– v1's bytes → `verify_failed different` with v1's `published`; <br>– none → `not_found`; <br>– another store hash or one flipped byte → no copy |
| E4 | `ready 0 0 0` once, nothing on the unchanged second check; the snapshot has the LeaseSet and is not `verified` after the failed checks |
| E5 | Snapshot fields; `ev` frames with `dest` and per-connection `seq`; filter (`session_down` only); `unsubscribe` (the next frame is the `status` response); empty, unknown or repeated event list → `bad_args`; `unknown_dest`; while events flood, the `subscribe` response is the first frame |
| E6 | 40 000 events at a connection that does not read → EOF after the buffered frames; another connection answers `status` |

Mutation check. Every mutant made `test-events` fail, at the assertion named:

| Mutant | Change | Caught by |
|---|---|---|
| M1 | Verification copy from the router's own buffer (upstream behaviour) | E3: the older copy was not reported as older |
| M2 | Events ignore the filter | E5: the `session_down`-only connection got `session_up` |
| M3 | No queue limit | E6: everything delivered, no EOF |
| M4 | No `session_down` on revoke | E1 |
| M5 | `ready` on every check | E4 |
| M6 | `drops` on every drop | E2 |
| M7 | `unsubscribe` keeps the subscription | E5: an event came before the `status` response |

## Level 2 — stand modes, local runs (2026-12-08)

### `ev1` — readiness and LeaseSet events

**First run: FAIL, criterion 5 only.** Timeline:

| Time | What happened |
|---|---|
| 03:51:56 | v1 (`published` 1796676716) acknowledged |
| 03:52:01 | v1 verified; the owner hands over v2 (1796676721) |
| 03:52:12 | The router asks for a new LeaseSet (tunnel change); the owner hands over v3 (1796676732) |
| 03:52:32 | v3 acknowledged (the router's 20 s publish delay had been running since v1) |
| 03:52:39 | v3 verified |

v2 was never stored. The router publishes only its current LeaseSet. The
criterion named v2 exactly, while ADR-018 C-6 accepts `published ≥` the
version that matters. Criteria 5 and 8 were corrected to that, before
delivery and before any CI run (`f5-test-matrix.md`). All other criteria
passed on that run.

The emulated full-suite run then showed the same effect for v1 (criterion 4),
see "Full suite" below; criteria 3 and 4 were corrected the same way. The
next local run passed. The one after it showed v2 published but replaced
three times before its check, so the verified version was newer than the
published one (criterion 5, step 3 in the matrix).

**Runs with the final criteria: 3 of 3 PASS** (v2 → verified version:
1796685593 → 1796685618; 1796685786 → 1796685796; 1796685987 →
1796686012).

The second local run in detail. It used the criteria after step 1 and also
meets the final ones:

| # | Result |
|---|---|
| 1 | Subscribe after SessionStatus: `ok`, `ready=false`, no LeaseSet; nothing handed over yet |
| 2 | `ready` `ready=true`, inbound 3, outbound 3 (seq 1) |
| 3 | `leaseset_published` v1 (1796678483), store hash = F-12 accept line (seq 2) |
| 4 | `leaseset_verified` v1 (seq 3) |
| 5 | The owner republished v2 (1796678488); the router again asked for v3 (1796678498) first. `leaseset_published` and then `leaseset_verified` for v3 (seq 4, 5) |
| 6 | 4 LeaseSet events, all with `published` from the owner's list and the same store hash |
| 7 | seq 1…5, `dest` = `srv.keys` |
| 8 | `srv.log`: `F-5: LeaseSet store acknowledged` and `published LeaseSet verified` for 1796678498 |
| 9 | `unsubscribe` ok; `status` `ready=true` |
| V7 | Store hash = F-12 accept line |

Also seen: the router re-verifies every 100 s (`leaseset_verified` repeats
for the same version); with the fix in place each repetition is a real
lookup of the floodfill's copy.

### `ev2` — session and drop events: PASS (first run)

| # | Result |
|---|---|
| 1 | `srv` subscribe [`session_up`, `session_down`, `drops`] ok; `cli` subscribe for A [`session_up`, `session_down`] ok |
| 2 | Allowlist and key ring through the channels; `ev2-ping` and `ev2-pong` delivered |
| 3 | `srv`: `session_up dir=in`, static = A's key. `cli`: `session_up dir=out`, static = the owner's LeaseSet key |
| 4 | `allowlist.remove` (revoked 1) → `srv`: `session_down reason=revoked`, A's key |
| 5 | `keyring.remove` (`ecies_sessions` [1, 0]) → `cli`: `session_down reason=revoked`, the owner's key |
| 6 | B's `ev2-ping2` not received; `srv`: `drops not_allowlisted=1` |
| 7 | `srv` seq [1, 2, 3], `cli` seq [1, 2]; only filtered event types; `dest` as subscribed |
| V7 | Store hash = F-12 accept line |

### Full suite, emulated workflow (2026-12-08)

The `build` and `e1` job steps were run verbatim from `build-i2pd-fork.yml`;
`ci-evidence.sh` then ran with `PUSH=0`.

- `build`: 9/9 patches applied; both builds clean; the eight unit tests pass
  in both builds; V1–V6 ok.
- `e1`: selftest `ALL PASS (124)`; **20 of 21 modes PASS**, including `ev2`,
  `ctl1` and `ctl2` with the new S4 check, and all 17 earlier modes with the
  verification fix in the router.
  - `ev1` failed criterion 4 only. v1 (1796684366) was acknowledged; within
    10 s the router asked for two newer versions, and the check verified
    1796684376.
  - V8 marked the record invalid, as it should.
  - Criteria 3 and 4 were then corrected (see `ev1` above). Of the next two
    local runs one passed and one failed criterion 5 (step 3). After step 3,
    three local runs out of three passed. The rest of the suite was not
    rerun; only `ev1`'s criteria changed.

# F-5 test matrix — events over the control channel

Design: [`f5-events.md`](f5-events.md). Criteria are fixed before the first
stand run and not revised after it. The unit tests (E1–E6) and mutations
(M1–M7) were written together with the code and ran before the stand modes
existed.

## Level 1 — unit test `tests/test-events`

Runs in the regular and the `-DINIM_TEST_HOOKS` build. The destination is a
real `ClientDestination`; the LeaseSets are real Encrypted LeaseSet2 built
with i2pd's own builder (as in `test-i2cp-els`).

| # | Check |
|---|---|
| E1 | `session_up` (`out` for a session not received as New Session); `session_down` `terminated` (`RemoveECIESx25519Session`), `revoked` (`RevokeECIESx25519Session`), `revoked` through `RemoveAllowedStaticKeys`; an unknown key gives nothing |
| E2 | `drops`: the first drop is reported at once with the totals; the next one within the interval is not |
| E3 | Verification copy from the received bytes. The floodfill holds the version published → `verified` with its `published`. It holds an older version → `verify_failed` `different` with the older `published`. Nothing → `verify_failed` `not_found`. Another store hash or a broken signature → no copy |
| E4 | `ready` only on a change; the snapshot carries the LeaseSet and is not `verified` after a failed check |
| E5 | Control channel: `subscribe` snapshot fields; `ev` frames carry `t`, `ev`, `dest`, `seq` (from 1, no gaps); the event filter; `unsubscribe` stops events; an empty, unknown or repeated event list → `bad_args`; an unknown destination → `unknown_dest`; with events flowing, the `subscribe` response comes before the first event |
| E6 | A subscriber that does not read is disconnected (EOF after its buffered frames); another connection keeps working |
| C1 (test-control, updated) | `hello` lists eight operations: the six of F-8, `subscribe`, `unsubscribe` |

Mutations. Each one must make `test-events` fail:

| Mutant | Change | Must be caught by |
|---|---|---|
| M1 | The verification copy is built from the router's own buffer (upstream behaviour) | E3 |
| M2 | Events ignore the subscription filter | E5 |
| M3 | No limit on frames queued for one connection | E6 |
| M4 | A revoked session gives no `session_down` | E1 |
| M5 | `ready` on every check, not only on a change | E4 |
| M6 | `drops` on every drop, not at the log cadence | E2 |
| M7 | `unsubscribe` does not remove the subscription | E5 |

## Level 2 — stand modes

Both modes use the F-8 setup:

- `srv` and `cli` run I2CP and the control channel only on Unix sockets, with
  no key-ring preload.
- `srv`'s Destination is an I2CP session (the owner) that builds its Encrypted
  LeaseSet2 (`inim.requireClientAuthLeaseSet=true`, no allowlist option).
- The probe reads events over the control channel while it services the I2CP
  sessions.

### `ev1` — readiness and LeaseSet events on the owner

| # | Criterion |
|---|---|
| 1 | `subscribe` on `srv`'s channel right after the owner's SessionStatus, before its first LeaseSet → `ok`, `ready=false`, no `leaseset` |
| 2 | `ready` event with `ready=true`, `inbound ≥ 1`, `outbound ≥ 1` |
| 3 | The first `leaseset_published`: store hash of `srv.log`'s first F-12 accept line, `published` one the owner handed over (corrected, see below) |
| 4 | After it, `leaseset_verified` with the same store hash and `published ≥` that of criterion 3 (corrected, see below) |
| 5 | The owner republishes (v2, newer `published`) → within 120 s each: a `leaseset_published` with `published ≥ v2`, then a `leaseset_verified` with `published ≥ v2` (corrected, see below) |
| 6 | Every `leaseset_published` and `leaseset_verified` names a `published` the owner handed over, with the store hash of 3 |
| 7 | Every event of the connection has `dest` = `srv.keys`' ident hash and `seq` 1, 2, 3, … without gaps |
| 8 | `srv.log` has the F-5 Info lines matching the events: `LeaseSet store acknowledged` with `published ≥ v2`, and `published LeaseSet verified` with the `published` of criterion 5's `leaseset_verified` (corrected, see below) |
| 9 | `unsubscribe` → `ok`; `status` → `ok`, `ready=true` |

V7: the store hash derived from `srv.keys` = the F-12 accept line (as `els*`, `ctl2`).

**Correction to criteria 3, 4, 5 and 8 (2026-12-08).** Made before delivery
and before any CI run, in two steps.

- **Old text.** The criteria named exact versions: v1 in 3 and 4, v2 in 5
  and 8.
- **Why exact versions cannot hold.** The router publishes and verifies only
  its current LeaseSet, and it asks the core for a new one on every tunnel
  change. A version replaced before its publish or its check is never
  confirmed. ADR-018 C-6 already accepts `published ≥` the version that
  matters.
- **Step 1, criteria 5 and 8.** Corrected after the first local run of `ev1`.
  11 s after the republish the router asked for v3. Its 20 s publish delay
  was still running, so v2 (1796676721) was never stored; v3 (1796676732) was
  published and verified instead. Criteria 1–4, 6, 7 and 9 passed on that
  run, and so did all of `ev2`.
- **Step 2, criteria 3 and 4.** Corrected after the emulated full-suite run.
  v1 (1796684366) was acknowledged. Within 10 s the router asked for v2 and
  v3, and the check after the acknowledgement verified v3 (1796684376), not
  v1. Criteria 1–3 and 5–9 passed on that run. The other 20 modes passed.
- **Step 3, criteria 5 and 8 again.** On a second local run after step 2:
  - v2 (1796685168) was published at 06:13:08;
  - the router asked for three newer versions before its check, and each
    one cancelled the pending check;
  - so v2 was acknowledged but never verified, and 1796685216 was verified.

  Step 1 had still required the verified version to be the one of the
  `leaseset_published` event.
- **New text.** No criterion names an exact version.
  - Criterion 3 is the first `leaseset_published`, with a version the owner
    handed over.
  - Criterion 4 is a `leaseset_verified` after it, with `published ≥` that
    version.
  - Criterion 5 is a `leaseset_published` with `published ≥ v2` followed by
    a `leaseset_verified` with `published ≥ v2`.
  - Criterion 8 checks the log lines for those.
  - Criterion 6 still requires that every confirmed version is one the owner
    handed over.

  This is the rule of ADR-018 C-6.

**Wait for criterion 4 (owner decision 2026-12-14).** The criterion text is
unchanged; it never had a time limit. The probe waited 60 s for the
`leaseset_verified` of criterion 4 and now waits 120 s, as criterion 5 always
did.

- **Why.** The owner's pool builds its five 3-hop inbound tunnels one after
  another for about a minute. Each new tunnel changes the LeaseSet, and each
  change cancels the router's pending check (5–8 s after a publication).
- **Evidence.** In CI run 49365548188 (commit `7bc4158`), attempts 1 and 3
  failed criterion 4 only. The first check came 89 s (attempt 1) and 67 s
  (attempt 3) after the first publication, both past 60 s; in attempt 2 it
  came within 60 s and all criteria passed. In both failed attempts the
  F-5 lines in `srv.log` show the check and the store hash of criterion 3.

### `ev2` — session and drop events

| # | Criterion |
|---|---|
| 1 | `srv`: `subscribe` with `events` [`session_up`, `session_down`, `drops`] → `ok`. `cli`: `subscribe` for client session A with [`session_up`, `session_down`] → `ok` |
| 2 | Allowlist and key ring through the channels, as in `ctl2`. A's key ring entry is linked to the owner's LeaseSet key (`static`). `ev2-ping` reaches the owner, `ev2-pong` reaches A |
| 3 | `srv`: `session_up` with `static` = A's key, `dir=in`. `cli`: `session_up` with `static` = the owner's LeaseSet key, `dir=out` |
| 4 | `srv` `allowlist.remove` of A's key → `srv`: `session_down` with A's key, `reason=revoked` |
| 5 | `cli` `keyring.remove` → `cli`: `session_down` with the owner's key, `reason=revoked` |
| 6 | A is destroyed. A new session B with the same static key gets its key ring entry and sends `ev2-ping2`. The owner receives nothing within 30 s, and `srv` gets a `drops` event with `not_allowlisted ≥ 1` |
| 7 | On each connection: no event type outside its filter; `dest` = that router's subscribed destination; `seq` 1, 2, 3, … without gaps |

V7: as `ev1`.

## Shared-file additions (parallel-work rules)

- New blocks in `e1-run.sh`, `e1-probe.py`, `ci-evidence.sh` V8.
- New entries in `CASES`, the V8 list, V2 (`test-events`), V5 (`TunnelPool`)
  and the workflow's unit-test lists.
- `inimctl.py` now keeps event frames instead of skipping them.
- The `ctl*` S4 check accepts the F-5 operation list: the six F-8 operations
  must be present (dated addendum in `f8-test-matrix.md`).

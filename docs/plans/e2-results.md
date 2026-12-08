# E-2 results — key ring with ≥ 20 remote Destinations on one session

**Verdict: PASSED.** Local PASS and mutation check, then the CI run of
record (20/20 modes PASS, V1–V8 ok) recorded below. AC-P1-E02 is COMPLETE.

- **Criteria:** [`e2-test-matrix.md`](e2-test-matrix.md), fixed before the first run.
- **Lane:** L2 stand. No router change.

| Field | Value |
|---|---|
| i2pd base | 2.61.0, commit `635b013a612ff47278ef02acf8580a28e10e26c5` (pinned) |
| Fork patches | `i2pd-fork/patches/0001–0008`, unchanged; test-hook build (the CI `e1` image), no `inim.test.*` option used |
| Stand | E-1 loopback network (netid 77): `ff1`, `ff2`, `srv`, `cli`. `srv` and `cli` run I2CP and the control channel on Unix sockets only (as in `ctl*`) |
| Peers | 25 owner I2CP sessions on `srv`, one Encrypted LeaseSet2 each (ADR-018, `build-els`); owner sessions with `inbound/outbound.quantity = 2`, `length = 1` |
| Client | one I2CP session on `cli`; key ring set over `cli`'s control channel (`keyring.set` × 29, `keyring.remove` × 1) |
| Runner | `e1-run.sh e2`; rule self-test `e1-selftest.sh`: 132 checks |
| Evidence | CI job `e1`; raw logs in the `ci-evidence` branch, `runs/<commit>/e1/<run-id>/e2-<time>/` |

## Evidence of record

`52495b2` is the code commit as delivered in the bundle (`git fetch`). If
the series is applied with `git am` instead, the commit id differs; the tree
is the same: `b159c7a3f7ffe9a3cdb3c78064458e80e2b3441f`.

| Run | Code | Result |
|---|---|---|
| CI [47915914631](https://github.com/kidulinim/inim/actions/runs/47915914631) (run of record) | `594bd82602b8f050646cf819ed91956ffc8aeaa1` (post-merge `main`) | `success`. **20/20 modes PASS**, V1–V8 ok. `build` 6 min, `e1` 86 min (2026-12-07 20:50–22:22 UTC). Evidence: `runs/594bd82602b8f050646cf819ed91956ffc8aeaa1/e1/47915914631-1/e2-20261207T221836Z/`. |
| Local, first run (2026-12-07, 17:35–17:39 UTC) | scripts as committed in `52495b2` | PASS, 3 min 50 s, 1 stand attempt; all criteria OK, V7 OK, secret scan clean |
| Local, mutant router (2026-12-07, 17:41 UTC) | `52495b2`; router with the mutation below | FAIL as required: criteria 4 and 6 |
| Local, fresh checkout of `52495b2` (2026-12-07, 17:46–17:56 UTC) | `52495b2`, clean tree | selftest ALL PASS (132); `case1` PASS and `ctl1` PASS (regression of the shared stand files); `e2` PASS again (all criteria OK, V7 OK, secret scan clean), 3 min 59 s, 1 stand attempt |

## Level 2 — stand mode `e2`, first local run

| # | Result |
|---|---|
| 0 | No `inim.test.*` in `srv`'s or `cli`'s config; no key-ring preload |
| C0 | 25/25 owner LeaseSets accepted by F-12, each under its own keys file's store hash of the day; 33 accept lines (republishes on RequestVariableLeaseSet), 0 refused, 0 unreadable inner layer. All 25 accepted within 30 s of owner 00 (17:38:33 → 17:39:03 UTC); all 25 store hashes on 2/2 floodfills before the first resolve |
| 1 | Empty ring: peer 00 → `result=1`; slice: `no key ring entry for <B00>` |
| 2 | 24 × `keyring.set` ok; `Key ring entry set for <B_i>` for all 24; `InimControl: keyring.set … -> ok` lines = 29 = ok answers |
| 3 | Round 1: 21/21 peers with their own credential → `result=0`, own identity; about one resolve per second |
| 4 | Swapped 01, 02 → `result=1`; each slice: `Client cookie DH not found` = 1, `no key ring entry` for self = 0 |
| 5 | `keyring.remove` 23 → `removed=true`, `ecies_sessions` [0, 0]; `Key ring entry removed for <B23>`; resolve → `result=1`, `no key ring entry for <B23>` |
| 6 | Unkeyed 24 (lists peer 00's credential) → `result=1`, `no key ring entry for <B24>` |
| 7 | Restored 01, 02, 23 → `result=0`, own identities; 24/24 keyed peers, 24 distinct identities |
| 8 | `no key ring entry` lines in the whole `cli.log` name exactly B00, B23, B24 |
| 9 | 24/24 owners received their own `e2-ping-NN`; 0 foreign labels; 0 pings at the unpinged owner 24 |
| 10 | `status` → `ok`, `ready=true` |
| V7 | `srv_store_hash` = the first F-12 accept line (owner 00) |

Observations (not criteria):

- No negative cache after a failed resolve: 01, 02 and 23 resolved within
  1–3 s after their own credential was set, as in `ctl1`.
- 25 owner Destinations on one router with the reduced tunnel settings: no
  publish problem, no F-12 refusal.
- Validators checked locally against this run dir (synthetic `build.log`,
  V7/V8 only, `PUSH=0`): V7 and V8 ok. Removing the `OK(e2): 8:` line makes
  V8 fail; a wrong `srv_store_hash` makes V7 fail.

## Mutation check

A test of "no cross-use" must fail on a router that cross-uses keys. One
mutant was built (not committed) and run with the same scripts:

| Mutant | Change in `LeaseSetDestination::HandleDatabaseStoreMessage` | Result |
|---|---|---|
| A | After a miss or a failed decrypt, try every other key-ring entry and keep the first that opens the LeaseSet | **FAIL** at 4 (01 and 02 resolved, `result=0`, with each other's ring entries) and 6 (24 resolved with peer 00's credential). 1, 5 and 8 still passed, as expected: an empty ring has nothing to try, 23's credential was in no entry, and the mutant still logs the miss before trying |

So criteria 4 and 6 carry the cross-use proof; 3 and 7 carry "correct key
per peer".

## Not shown by E-2

- The product-level test through the Rust core (Phase 4, §15.1).
- Ring sizes beyond 24 entries, and lookup cost as the ring grows.
- Run-time revoke timing (E-5) and client-list capacity (E-6).

# Phase 4 — results

Criteria: [p4-test-matrix.md](p4-test-matrix.md). Plan: [p4-plan.md](p4-plan.md).

## WP1 — I2CP and control-channel client (`crates/inim-i2cp`)

**Status:** COMPLETE — criteria met in the CI run of record 50139658594
(commit `27eb5b6`, workflow `build-core`: `msrv`, `core`, `p4-stand` all
success).

### Local runs (before the first CI run)

Machine: 2 cores; the fork's test-hook router built from the pinned i2pd
with patches `0001–0021`; `crates/ci/p4-stand.sh` as CI runs it.

| Run | Result | Notes |
|---|---|---|
| 1 | S1, S2 PASS; S3 FAIL | test procedure: the client was subscribed after its first LeaseSet, so its readiness was only in the `subscribe` snapshot, never an event. Fixed: both sessions are subscribed before either LeaseSet is handed over (S3 wording made explicit) |
| 2 | S1 … S10 PASS; S11 FAIL | test procedure: after DestroySession the router sends SessionStatus 0 and then closes the I2CP connection (upstream behaviour, `I2CPSession::DestroySessionMessageHandler` → `Terminate`); the test took the close for an error. Fixed: a close after DestroySession is expected and recorded |
| 3 | S0 … S11 PASS | S2 (Encrypted LeaseSet verified) 33 s; whole test 70 s |
| 4 | S0 … S11 PASS | S2 67 s (the router asked for 5 LeaseSets while its tunnels settled, 3 `leaseset_published` before `leaseset_verified`); whole test 103 s. S2's budget set to 180 s before the first CI run |

Observed in the passing runs: the b33 lookup fails closed before
`keyring.set` (result 1) and succeeds at the first lookup after it; the
first Datagram2 of a cold client arrives on the first send (MessageStatus 1,
then 4); the forged Datagram3 is never delivered; `allowlist.remove` reports
`revoked=1`, `ecies_sessions` 1 → 0 and `session_down` with reason
`revoked`.

### Mutations (each on a full stand run; source restored after each)

| # | Mutation | Killed by |
|---|---|---|
| M1 | one bit of the plain LeaseSet2 signature flipped | S0/V1 (byte mismatch with i2pd's encoder) and the router: it refused the LeaseSet and closed the client's I2CP connection (S2 ended with "connection closed by the router") |
| M2 | Datagram2 signed over the **sender's** hash (upstream bug U1, `f9-datagrams.md`) | S5: the router delivered all three (`srv.log`: `F-9: datagram2 from …: bound` — with the sender's LeaseSet cached it does not check the signature), the Rust check over the receiver's hash refused them. The receiver's own verification is what catches this |
| M3 | the owner's session without `inim.requireDatagramSender` | S7: the forged Datagram3 was delivered |

### Vectors

`tests/vectors/keyhelper.txt` was made by `gen-keyhelper-vectors.sh` with the
stand's `e1-keyhelper` built against the fork's `libi2pd.a`; every value
matched at the first comparison (identity, keys file, X25519, b33, key-ring
id, SessionConfig, signature, CreateLeaseSet2 body), as did the five
control-channel frames against `inimctl.py`. The stand job repeats the
comparison with a freshly built keyhelper and fresh keys (S0).

### CI run 50075422766 (commit `48492ba`) — not a run of record

- `p4-stand`: success, P1–P4 ok; stand started at the first attempt; every
  row S1–S11 PASS (S2: Encrypted LeaseSet verified in 18 s; the router asked
  for one LeaseSet per session; S4 lookup refused before `keyring.set`, found
  at the first lookup after it; S5 first Datagram2 delivered at the first
  send; S9 `revoked=1`, `ecies_sessions` 1 → 0); the stand tests took 55 s.
- `core`: failure (C1 `v1_fault_campaign`): Phase 3 row V1 at seed 1016,
  `e missing s1016 m30 c`. Not WP1's code: a defect of the host scheduler,
  Phase 3 results finding 14, fixed with row V13. U1, V1 (`keyhelper_vectors`)
  and V2 (`control_frames_match_inimctl`) passed in that job.

### Run of record: CI run 50139658594 (commit `27eb5b6`)

Evidence: `ci-evidence` → `runs/27eb5b6…/core/50139658594-1/` and
`runs/27eb5b6…/p4/50139658594-1/`.

| Check | Result |
|---|---|
| `core` | `overall: success`, `validation: C1-C9 ok`, 171 tests passed; U1 (26 unit tests), V1 `keyhelper_vectors` ok, V2 `control_frames_match_inimctl` ok |
| `msrv` | success (`inim-i2cp` builds on Rust 1.90) |
| `p4-stand` | `overall: success`, `validation: P1-P4 ok`; stand started at the first attempt; `keyhelper_live` (S0) and `stand_wp1` ok; stand tests 89 s |
| S1 | 12 operations on both control channels, `impl` `i2pd-inim` 2.61.0 |
| S2 | Encrypted LeaseSet taken, `ready`, `leaseset_verified` after 53 s (budget 180 s); the router asked for 4 LeaseSets, 2 `leaseset_published` before the verification, 0 `leaseset_verify_failed` |
| S3 | the client's Rust-built LeaseSet2 taken (5 requests), `ready` as an event |
| S4 | b33 lookup: result 1 before `keyring.set`, 0 at the first lookup after it |
| S5 | Datagram2 delivered at the first send (MessageStatus 1, then 4), signature verified over the owner's hash; `session_up` `in` for the client's key |
| S6 | Datagram3 owner → client delivered |
| S7 | genuine Datagram3 delivered, the forged one not |
| S8 | `ready`, allowlist on with 1 key, `ecies_sessions` 1, all drop counters 0 |
| S9 | `allowed=0`, `revoked=1`, `ecies_sessions` 1 → 0, `session_down` `revoked`, nothing delivered after |
| S10 | `keyring.remove` true, `transit.get` fields present, `unsubscribe` ok |
| S11 | SessionStatus 0 on both; the router closed both connections |

Earlier CI run 50075422766 (`48492ba`) had `p4-stand` green and `core` red
on Phase 3 finding 14; this run is on the fix and also re-confirms V1 (20
seeds, four of them with a rejoin) and the new V13.

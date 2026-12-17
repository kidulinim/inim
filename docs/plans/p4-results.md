# Phase 4 — results

Criteria: [p4-test-matrix.md](p4-test-matrix.md). Plan: [p4-plan.md](p4-plan.md).

## WP1 — I2CP and control-channel client (`crates/inim-i2cp`)

**Status:** implemented; `p4-stand` green in CI run 50075422766; run of
record pending (that run's `core` job failed on Phase 3 finding 14, below).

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

### Run of record

Pending: the next `build-core` run, on the commit with finding 14's fix.

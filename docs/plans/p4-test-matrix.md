# Phase 4 — test matrix

Criteria fixed **before the first run** of each work package (plan:
[p4-plan.md](p4-plan.md) §5; spec v0.12 §13 Phase 4). A criterion changes
after its first CI run only with an owner decision, recorded here with the
date. Results: `p4-results.md` (written at each close-out).

Lane L3 (`crates/`). The stand job uses `i2pd-fork/scripts/` read-only.

## WP1 — I2CP and control-channel client (`crates/inim-i2cp`)

**Met** in CI run 50139658594 (commit `27eb5b6`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

No register row closes with WP1: it is the base of WP2 (AC-P1-F03), WP3
(D05, D09, AC-T-06 … AC-T-10, AC-T-31) and WP6 (D07).

### Without the stand (job `core`, every test of the workspace)

| Row | Test | Pass criterion |
|---|---|---|
| U1 | `inim-i2cp` unit tests (`base`, `keys`, `mapping`, `msg`, `client`, `ls2`, `datagram`, `control`) | all pass: I2P base64/base32, CRC-32 check value, b33 round trip; Destination layout as i2pd's `IdentityEx` (padding block repeated 7 + 3 times), other key types refused, keys file round trip and mismatch refused, `Debug` prints the address only; Mapping bytes as the keyhelper writes them, sorted, `=`/`;` refused; every I2CP message the fork uses encodes/decodes, truncated bodies refused, SendMessage over 62 686 bytes refused (F-9 §3 item 7); a router frame over 65 535 bytes refused; plain LeaseSet2 layout and signature; gzip: one member, FLG 0, stored blocks, CRC/ISIZE/NLEN/trailing byte/compressed block refused, 64 KiB limit; Datagram2 signed over the target's hash (replay to another Destination fails), options and offline signatures refused; control: hello, request/response pairing with an event in between, `ok: false` → refused code, `error` frame, event `seq` gap refused, key bytes zeroised after the write |
| V1 | `keyhelper_vectors` | the committed vectors of the stand's `e1-keyhelper` (`tests/vectors/keyhelper.txt`, made by `gen-keyhelper-vectors.sh`): the i2pd keys file loads and is written back byte-equal; identity hash, identity bytes, X25519 public key, b33 address and key-ring id equal i2pd's; SessionConfig, signature and the CreateLeaseSet2 body of a plain LeaseSet2 with two leases are **byte-equal** to i2pd's |
| V2 | `control_frames_match_inimctl` | `hello`, `keyring.set` (with `static`), `allowlist.add`, `subscribe` (with `events`) and `transit.set` frames are byte-equal to the stand's `inimctl.py` |

### On the stand (new job `p4-stand`, `crates/ci/p4-stand.sh`)

Stand: the fork's test-hook router, four loopback routers (`e1-stand.sh`),
I2CP and control channel on Unix sockets on srv and cli. The owner's
Destination is an I2CP session on srv (`inim.requireClientAuthLeaseSet`,
`inim.allowlist`, `inim.requireDatagramSender`); its Encrypted LeaseSet comes
from `e1-keyhelper build-els` (DH client auth for the client's key) until
WP2. The client is an I2CP session on cli (`i2cp.dontPublishLeaseSet`,
`inim.requireDatagramSender`) whose plain LeaseSet2 is built in Rust. Keys
are fresh per run. One test binary, rows in order; a failed row ends the
test (later rows depend on it).

| Row | Pass criterion | Budget |
|---|---|---|
| S0 (`keyhelper_live`) | V1's checks against vectors made by the keyhelper built in this job | — |
| S1 | both control channels answer `hello` v1 with exactly the twelve operations (F-8, F-5, F-6) | — |
| S2 | `subscribe` and `allowlist.add` (allowed = 1) on the owner's Destination; the router asks for a LeaseSet and takes the Encrypted LeaseSet; events `ready` (true) and `leaseset_verified` arrive | 180 s |
| S3 | the client's Rust-built plain LeaseSet2 is taken: the router asks for it and the session reports `ready` (true) as an event (both sessions are subscribed before their first LeaseSet) | 60 + 30 s |
| S4 | HostLookup of the owner's b33 from the client session: before `keyring.set` result ≠ 0 (fail closed, F-11); after `keyring.set` (with the owner's static key) result 0 and the Destination equals the owner's | 30 s per lookup, 3 lookups after `keyring.set` |
| S5 | client → owner Datagram2 delivered and its signature verifies over the owner's hash (verified in Rust); `session_up` with the client's static key, `dir` `in`, on srv | 20 s per send, ≤ 3 sends; event 10 s |
| S6 | owner → client Datagram3 (`fromhash` = owner) delivered | 30 s |
| S7 | a Datagram3 from the client claiming a hash the owner's router does not know is **not** delivered; a genuine Datagram3 sent after it is | 30 + 5 s |
| S8 | `status` of the owner's Destination: `ready`, allowlist enabled with 1 key, `ecies_sessions` ≥ 1 | — |
| S9 | `allowlist.remove` of the client's key: `allowed` 0, `revoked` ≥ 1, `ecies_sessions` before ≥ 1 and after < before; `session_down` with reason `revoked` for that key; a Datagram2 sent after it is not delivered | event 10 s; 30 s |
| S10 | `keyring.remove` on cli returns `removed` true; `transit.get` has `enabled`, `share`, `max_tunnels`, `transit_tunnels`, `congestion`; `unsubscribe` ok on both | — |
| S11 | DestroySession on both sessions → SessionStatus 0 on both (the router then closes each I2CP connection; recorded, not a criterion) | 10 s |

A failed stand **start** is retried once (infrastructure; named in the
results). The tests are not retried.

### Evidence (`crates/ci/p4-evidence.sh`, `runs/<sha>/p4/<run id>-<attempt>/`)

| Check | Rule |
|---|---|
| P1 | `p4-wp1.txt`: exactly the rows S1 … S11, each `PASS` |
| P2 | `p4-test.log`: `keyhelper_live ... ok` and `stand_wp1 ... ok`; no `FAILED`; the stand binary reports `2 passed` |
| P3 | `p4-run.txt`: `stand_started attempts=1` or `=2`; `tests rc=0` |
| P4 | `p4-router.log`: every patch of `i2pd-fork/patches/` applied (`Applying:` count = number of patch files) and the hook symbol present |

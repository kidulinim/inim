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

## WP2 — Encrypted LeaseSet builder (`crates/inim-els`)

**Met** in CI run 50167011729 (commit `7f64702`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

Criteria fixed on 2026-12-18, before the first run. With the CI run of
record WP2 closes **AC-P1-F03** (the core pads the client list: one bucket,
T = 82) and ADR-018 **C-7** (the `els*` stand modes with the Rust builder).

The builder (ADR-018 C-1 … C-3, ADR-023, E-6):
- inner standard LeaseSet2 signed with the Destination key, flag
  `published-encrypted` (`0x0004`), one ECIES-X25519 key (the session's), at
  most **L_max = 3** leases: the three latest-ending of the router's last
  offer, in the router's order;
- outer layer: RedDSA blinding (sig type 11) for the UTC day of `published`,
  both layers, DH client authorisation; the entries are the authorised
  clients, the **self entry** (the LeaseSet key, so the router reads the inner
  layer, F-12) and **dummies** (DH entries for random keys nobody holds, top
  bit clear like every real X25519 key, so a dummy looks like a client),
  in random order, with entries + leases = **82**: every INIM LeaseSet is
  **3991 bytes** (E-6: 711 + 40·T; 3992 with the store type byte); at most
  78 clients, whatever the number of leases;
- `published` strictly newer than the last one; `expires` =
  min(last lease end, next 00:00 UTC) − `published` (without a lease
  min(600 s, next 00:00 UTC)); no time left → refused.

**Reference.** i2pd's own code, not a re-implementation:
`crates/inim-els/tests/cxx/els-check.cpp` links the fork's `libi2pd.a`
and runs `BlindedPublicKey`, `LocalEncryptedLeaseSet2`, the client path of
`LeaseSet2` and the fork's F-12 constructor. i2pd's random bytes come from an
injected OpenSSL `RAND_METHOD`; both builders draw the same 208 bytes in the
same order (outer salt 32, auth cookie 32, ephemeral key 32, inner salt 32,
RedDSA nonce seed 80). The plan (§5) named `e1-keyhelper build-els` as the
reference; it shuffles the entries and draws randomness itself, so it cannot
give a byte-level vector — `els-check` runs the same i2pd code with the
entries, the time and the randomness given.

### Without the stand (job `core`)

| Row | Test | Pass criterion |
|---|---|---|
| U2 | `inim-els` unit tests of `blind` and `reddsa` | UTC dates (2000-02-29, 2029-12-31 → 2030-01-01, no 2100-02-29) and the next midnight; the blinded secret key's point equals the publicly blinded key, and the key changes with the day; a RedDSA signature verifies as Ed25519 under the blinded key, fails for another message, changes with the nonce seed and is the same for the same seed |
| W1 | `size_is_one_bucket_whatever_the_counts` | 0 … 5 offered leases × 0, 1, 10 and 78 clients: every LeaseSet 3991 bytes, leases = min(offer, 3), clients + self + dummies + leases = 82 |
| W2 | `every_client_and_the_self_entry_open_it_nobody_else` | five clients and the self key open it (Rust `open`) and read the expected inner LeaseSet2 (`published`, `expires`, 80 entries); a stranger → not authorised; another Destination's key fails; one flipped ciphertext bit fails the signature |
| W3 | `c3_rules` | `published` equal to or older than the last → refused, one second newer → built; without a lease 600 s, at 23:58:20 UTC 100 s; with leases the last end, capped at midnight; an ended lease → refused; of five leases the three latest-ending, in the router's order |
| W4 | `client_list_limits` | 79 clients refused with 0, 1, 2 and 3 leases (the cap is 78 whatever the router offers, so a list taken once is always taken); 78 taken with each, entries = 82 − leases; a duplicate key, a client equal to the self key, a key with the top bit set → refused; every dummy has the top bit clear; the self entry has no fixed place |
| W5 | `i2pd_vectors` | the committed vectors (`tests/vectors/els-i2pd.txt`, made by `gen-els-vectors.sh` with `els-check`): blinded public and secret key, subcredential, store hash and b33 for 2026-12-18, 2028-02-29 and 2030-01-01 equal i2pd's; two whole LeaseSets — 2 leases + 80 entries at 08:26:40 UTC, 1 lease + 81 entries at 23:58:20 UTC — **byte-equal** to i2pd's for the same keys, entries, time and random bytes (208 drawn by each); the inner LeaseSet2 equal; `expires` 610 and 100 as i2pd computed; every client and the self key open them, a stranger does not |

### On the stand (job `p4-stand`, `crates/ci/p4-stand.sh`)

| Row | Pass criterion |
|---|---|
| W6 (`live_against_i2pd`, part 1) | `gen-els-vectors.sh` run in the job (fresh keys, fresh randomness, the job's `libi2pd.a`): every check of W5 holds |
| W7 (`live_against_i2pd`, part 2) | a LeaseSet built by `inim_els::build` with the OS's randomness, the current time, 5 clients and 5 offered leases (3 used, 73 dummies): 3991 bytes; i2pd's client path opens it with each client key and the self key and reads the same inner LeaseSet2 as `inim-els`; refuses a stranger; the fork's F-12 check accepts it (no error) with the same store hash |
| W8 (ADR-018 C-7) | `i2pd-fork/scripts/e1-run.sh` modes `els1`, `els2`, `elsdeny`, `elsrevoke`, each on its own stand after the WP1 stand has stopped, with `E1_ELS_BUILDER` = the example `stand-build-els` (the owner's every LeaseSet built by `inim-els`): each mode rc 0, the probe's `PASS`, every criterion of [adr018-test-matrix.md](adr018-test-matrix.md) `OK` (els1 7, els2 5, elsdeny 7, elsrevoke 7) and no `FAIL`; every F-12 accept line of the mode is a LeaseSet in `els-builder.log` with equal `published` and store hash, 3991 bytes, leases + clients + dummies + 1 = 82 (so `els1` resolves an 82-entry LeaseSet, and the republish of `elsrevoke` is one too) |

Without a lease the fork's F-12 refuses every Encrypted LeaseSet2 ("inner
LeaseSet2 expired", the keyhelper's as well, checked with `els-check`): the
router asks for a LeaseSet only once it has a lease, so the stand never sends
one. The builder still makes them (W3) for ADR-024's slot LeaseSet, whose
publication WP4 verifies.

`e1-run.sh` gets one block for W8 (L2 rule: an own block; ADR-018 C-7):
with `E1_ELS_BUILDER` set, `build-els` in DH mode goes to that program and
every other helper call to `e1-keyhelper`; unset — every existing job — the
script behaves as before.

### Evidence (added to `crates/ci/p4-evidence.sh`)

| Check | Rule |
|---|---|
| P5 | `p4-els-live.log`: `live_against_i2pd ... ok`, `1 passed`, no `FAILED`; `p4-run.txt`: `els_live rc=0` |
| P6 | for each of the four modes: `p4-run.txt` `els_mode <mode> rc=0`; `els/<mode>.txt` has the probe's `PASS`, exactly the mode's count of `OK(<mode>)` lines, no `FAIL`, at least one F-12 accept line, and each accept line matches a line of `els-builder.log` (3991 bytes); every line of `els-builder.log` has 3991 bytes and 82 entries + leases |

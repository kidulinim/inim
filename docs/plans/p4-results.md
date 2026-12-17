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

## WP2 — Encrypted LeaseSet builder (`crates/inim-els`)

**Status:** COMPLETE — criteria met in the CI run of record 50167011729
(commit `7f64702`, workflow `build-core`: `msrv`, `core`, `p4-stand` all
success). Closes AC-P1-F03 and ADR-018 C-7.

### Run of record: CI run 50167011729 (commit `7f64702`)

Evidence: `ci-evidence` → `runs/7f647022…/core/50167011729-1/` and
`runs/7f647022…/p4/50167011729-1/`, checked by L2 from that branch.

| Check | Result |
|---|---|
| `core` | `overall: success`, `validation: C1-C9 ok`, 180 tests passed (171 before WP2); U2 (`blind`, `reddsa`), W1 `size_is_one_bucket_whatever_the_counts`, W2 `every_client_and_the_self_entry_open_it_nobody_else`, W3 `c3_rules`, W4 `client_list_limits`, W5 `i2pd_vectors` ok |
| `msrv` | success (`inim-els` builds on Rust 1.90) |
| `p4-stand` | `overall: success`, `validation: P1-P6 ok`; stand started at the first attempt; WP1 rows S1 … S11 PASS again (`keyhelper_live`, `stand_wp1` ok, 99 s) |
| W6, W7 | `live_against_i2pd` ok (0.7 s): fresh vectors byte-equal with the job's `libi2pd.a`; a Rust-built LeaseSet opened by i2pd with every authorised key, refused for a stranger, accepted by F-12 |
| W8 `els1` | rc 0, 175 s; 7 of 7 `OK`; 3 LeaseSets accepted, all Rust-built (1, 2, 3 leases); resolve 22:06:11 result 0, ping received at once, pong 2 s later |
| W8 `els2` | rc 0, 181 s; 5 of 5 `OK`; 3 LeaseSets accepted; resolve refused (result 1, `Client cookie DH not found` on cli) |
| W8 `elsdeny` | rc 0, 204 s; 7 of 7 `OK`; 5 LeaseSets accepted; resolved, the ping dropped by F-4 (`not_allowlisted=1`, one line) |
| W8 `elsrevoke` | rc 0, 190 s; 7 of 7 `OK`; 5 LeaseSets accepted; the unsolicited republish (published 1797545729) accepted once and confirmed 12 s later; a fresh session B refused (result 1) |
| `els-builder.log` | 16 lines = the 16 F-12 accept lines of the four modes; every one 3991 bytes, leases + clients + dummies + 1 = 82 |

The coder's report of this run gave four of elsrevoke's five accept lines
(1797545725 left out when copying); `els/elsrevoke.txt` in `ci-evidence`
has all five and P6 checked them.

### Reference and vectors

i2pd's own code is the reference: `tests/cxx/els-check.cpp` on the fork's
`libi2pd.a` (patches `0001–0021`) with an injected OpenSSL `RAND_METHOD`.
i2pd's builder drew exactly 208 random bytes per LeaseSet (outer salt, auth
cookie, ephemeral key, inner salt, RedDSA nonce seed), in the order
`inim-els` draws them. `tests/vectors/els-i2pd.txt` (`gen-els-vectors.sh`):
blinding for 2026-12-18, 2028-02-29 and 2030-01-01 and two whole LeaseSets
(2 leases + 80 entries; 1 lease + 81 entries at 23:58:20 UTC) — every value
equal at the first full comparison, the LeaseSets byte for byte (3991 bytes
each). One finding while building the vectors: the RedDSA secret is the
**clamped** SHA-512 half of the Ed25519 seed (as i2pd's
`BlindedPublicKey::BlindPrivateKey`); `ed25519-dalek`'s
`to_scalar_bytes()` returns it unclamped, so `inim-i2cp`'s
`signing_scalar_bytes()` clamps it.

Checked with `els-check` beyond the criteria: of 150 LeaseSets built by the
example with fresh keys, all 113 with 1 to 3 leases passed the fork's F-12
check and opened for the client; the 37 without a lease were refused
("inner LeaseSet2 expired"), as are the keyhelper's — the reason for the
note on leases in the test matrix.

### Local runs (before the first CI run)

Machine: 2 cores; the fork's test-hook router from the pinned i2pd with
patches `0001–0021`.

| Run | Result | Notes |
|---|---|---|
| 1 (the four modes by hand, `E1_ELS_BUILDER`) | els2, elsdeny PASS; els1, elsrevoke FAIL | els1: the stand — cli's session A got no inbound tunnel in 90 s (13 build requests timed out, none refused; the owner's LeaseSet was accepted 4 times and was on both floodfills); not the builder. elsrevoke: **my error** — the builder binary was rebuilt with the unit-level mutations (below) while the mode ran; the router refused the mutated LeaseSet (F-12, `Client cookie DH not found`). Invalid run; since then `p4-stand.sh` gives the modes a copy of the builder |
| 2 (`crates/ci/p4-stand.sh` as CI runs it) | everything PASS, `exit 0` | WP1 rows S0 … S11 (stand at the first attempt, tests 83 s); W6, W7 (`live_against_i2pd`, 0.6 s); W8: els1 171 s, els2 171 s, elsdeny 209 s, elsrevoke 210 s, every mode rc 0 with all its `OK` lines (7, 5, 7, 7) and the probe's PASS; 16 F-12 accept lines (els1 3, els2 1, elsdeny 4, elsrevoke 8), each a Rust-built LeaseSet in `els-builder.log`, all 3991 bytes, 82 entries + leases (1 to 3 leases). `p4-evidence.sh` on these outputs (`PUSH=0`): P1–P3, P5, P6 ok; P4 has no router build log locally |

In run 2: els1 resolved the 82-entry LeaseSet, ping and pong delivered
(resolve 21:22:21, ping 21:22:22, pong 21:22:24); els2 resolve refused
(result 1, `Client cookie DH not found` on cli); elsdeny resolved and the
ping was dropped by F-4; elsrevoke: the unsolicited republish accepted once
(published 1797543115 at 21:31:55), publish confirmed at 21:32:06 (11 s), a fresh session B
refused (result 1).

### Mutations

Unit level (source restored after each; `cargo test -p inim-els`):

| # | Mutation | Killed by |
|---|---|---|
| M1 | dummy keys keep the top bit | W1, W2, W3, W4 (i2pd ignores such a key; the builder refuses it) |
| M2 | ChaCha20 counter 0 instead of 1 | W5 (not byte-equal with i2pd) |
| M3 | entries not shuffled | W4 (the self entry always last) |
| M4 | `expires` not capped at midnight | W3 |
| M5 | bucket 81 | W1 |
| M6 | blinding for the next day | W2 |
| M7 | auth cookie and ephemeral key drawn in swapped order | W5 |
| M8 | the three earliest-ending leases | W3 |
| M9 | no self entry | W2, W4 |

On the stand: M9 as the builder of `els1` — the router refused the LeaseSet
(`Client cookie DH not found`, F-12 refused), C1, C3 and rows 1–4 FAIL,
rc 1.

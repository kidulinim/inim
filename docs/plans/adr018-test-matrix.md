# ADR-018 test matrix — Encrypted LeaseSet built by the core over I2CP

Criteria are fixed before the first run and not revised after it (same rule as
E-1 and F-4). Decision record: [ADR-018](../adr/ADR-018-encrypted-leaseset-construction.md).
Results: [`adr018-results.md`](adr018-results.md).

## What is tested

The router side of ADR-018 on the pinned fork:

- patch `0006`: F-4 options for I2CP sessions;
- patch `0007`: F-12, I2CP ingestion of an Encrypted LeaseSet2 that the client
  built and signed, with per-client DH auth.

The "core" in these tests is a stand-in. The probe answers RequestVariableLeaseSet
with a LeaseSet built by `e1-keyhelper build-els`, which uses i2pd's own builder:
the format the peers' routers parse. The Rust core's builder is tested against
this same stand in Phase 4.

## Level 1 — unit tests (both builds)

`tests/test-i2cp-els` prints `test-i2cp-els: all checks passed`.

| # | Input | Required |
|---|---|---|
| L1 | Stock ingestion (`LocalEncryptedLeaseSet2 (identity, buf, len)`) of a DH-auth LeaseSet | No inner LeaseSet, store hash zero (the defect, fixed below) |
| L2 | F-12 ingestion, self entry present | Accepted; store hash = `BlindedPublicKey(identity).GetStoreHash(date)`; inner LS2 byte-equal to the built one |
| L3 | Same LeaseSet read as a client | The authorised client and the self key read it; a stranger's key does not |
| L4 | No self entry | Refused, store hash zero, reason names the client-auth entry |
| L5 | Session holds a different X25519 key | Refused |
| L6 | LeaseSet of another Destination | Refused |
| L7 | No client auth | Refused when `requireClientAuth`; accepted otherwise |
| L8 | One ciphertext byte flipped | Refused |
| L9 | Outer expiry after the next UTC midnight (re-signed) | Refused, reason names the blinding day |
| L10 | Inner LS2 lists another X25519 key | Refused |
| I1 | `I2CPDestination`, `inim.requireClientAuthLeaseSet=true`, type-3 LS2 | Refused (current published = 0) |
| I2 | Valid Encrypted LS2 | Accepted |
| I3 | Same version again | Refused, not newer |
| I4 | Newer version without the self entry | Refused, previous one stays |
| I5 | Newer valid version | Accepted (republish) |

`tests/test-allowlist` check 5: a `LeaseSetDestination` that is not a
`ClientDestination` gets the allowlist from its options.

Mutation check before acceptance. Each mutant must make a test fail:

| Mutant | Change |
|---|---|
| M1 | Ingestion passes no key to the inner-layer decryption |
| M2 | No expiry-within-day check |
| M3 | No "inner lists the session key" check |
| M4 | No not-newer check in `LeaseSet2Created` |
| M5 | No `requireClientAuth` check in ingestion |
| M6 | `LeaseSet2Created` does not refuse other types under the option |
| M7 | `ReadAllowlist` back in `ClientDestination` only |

## Level 2 — stand modes

The stand is the E-1 loopback network (netid 77, `ff1`, `ff2`, `srv`, `cli`) with two changes:

- `srv` runs I2CP on port 7655 and no server tunnel;
- the **owner** is an I2CP session on `srv` with Destination `srv.keys`, options
  `inim.requireClientAuthLeaseSet=true`, `inim.allowlist=true`, and one
  `inim.allowlist.key.000`.

The owner answers every RequestVariableLeaseSet with `build-els`. The auth list is:

- the client credential (or a random key), always plus the self entry;
- in random order.

The **client** is the probe's I2CP session on `cli`. It has a key-ring preload
(the E-1 client credential for `srv`'s blinded identity) and a fixed LeaseSet
X25519 key, its static key for F-4.

### Common criteria (every mode)

| # | Criterion |
|---|---|
| C1 | `srv.log` has at least one `I2CP: F-12: Encrypted LeaseSet2 accepted: store hash S, published T` line. For every such line, S = `e1-keyhelper storehash srv.keys <UTC date of T>`. There is no `F-12 ... refused` line and no `Couldn't extract inner layer` line. |
| C2 | `srv.log` has `Destination: F-4 inbound allowlist enabled, 1 key(s)`: the I2CP session read the options. |
| C3 | Before the client resolves, both floodfills log `Store request: LeaseSet2 of type 5 for S` for the S of the first accept line. This is the stand's mesh gate, moved from stand start to after the owner publishes. |
| V7 | The mode file's `srv_store_hash=` equals the store hash in the same run's `srv.log` accept line (identity binding of the run dir). |

### `els1` — authorised and allowlisted, two-way

The auth list is the client credential plus self; the allowlist is the client's static key.

| # | Criterion |
|---|---|
| 1 | The client resolves `srv`'s b33: `HostReply result=0` with `SHA256(identity)` = `srv.keys` identity. |
| 2 | The client sends raw datagram `els1-ping`; the owner receives a payload containing it within 30 s. |
| 3 | The owner sends `els1-pong` to the client's Destination; the client receives it within 30 s. |
| 4 | `drop_report` on `srv.log` from the ping: `lines=0`. |

### `els2` — client not in the auth list

The auth list is a random key plus self; the client holds the right `srv` credential.

| # | Criterion |
|---|---|
| 1 | The client resolve returns `HostReply result=1` within 30 s, not a timeout. |
| 2 | `cli.log` has `LeaseSet2: Client cookie DH not found` at or after the resolve: the LeaseSet was fetched under the right store hash and excluded this client. |

### `elsdeny` — in the auth list, not allowlisted (F-4 on an I2CP session)

The auth list is the client credential plus self; the allowlist is a random other key.

| # | Criterion |
|---|---|
| 1 | The client resolve returns `result=0` with `srv`'s identity. |
| 2 | The client sends `elsdeny-ping`; the owner receives nothing within 30 s. |
| 3 | `drop_report` on `srv.log` from the ping: `not_allowlisted ≥ 1`, `lines ≤ 3`. |
| 4 | `f4_noise_count` on `srv.log` from the ping: 0. |

### `elsrevoke` — republish without the client

The auth list starts as the client credential plus self; the allowlist is the client's static key.

| # | Criterion |
|---|---|
| 1 | Session A resolves (`result=0`, `srv` identity); `elsrevoke-ping` reaches the owner within 30 s. |
| 2 | The owner republishes without being asked (unsolicited CreateLeaseSet2): a random key plus self, published T2 > T1. `srv.log` has exactly one accept line with published T2, within 5 s. |
| 3 | `srv.log` has `Publishing LeaseSet confirmed` after the T2 accept line, within 60 s. |
| 4 | A new client session B (empty cache, same key ring) resolves after that confirmation: `HostReply result=1`, and `cli.log` has `Client cookie DH not found` at or after B's resolve. |

## Run-level

- All 17 modes pass in one CI run: 10 E-1, 3 F-4, 4 ADR-018.
- V1–V8 ok, with V7 and V8 extended to the `els*` mode files.

## Procedure addendum (2026-12-07, after CI run 47712375941)

The criteria above are unchanged. The first CI run on the ADR-018 commit failed
two modes for test-side reasons, both in the stand's stand-in for the core:

| Mode | What happened | Fix (procedure only) |
|---|---|---|
| `els1` | Ran at 23:59 UTC. The owner published at 23:59:16 with expiry capped at 00:00:00. The floodfills dropped the LeaseSet three to five seconds later: less than 51 s was left, see ADR-018 fact 8. The resolve at 23:59:23 found nothing. | `e1-run.sh` does not start a mode in [23:45:00, 00:00:30) UTC (`midnight_guard_wait`, selftest T116–T119). `case6` is exempt: its expiry wait is built to handle the day change. |
| `elsdeny` | The router asked for a LeaseSet twice in one second. The stand-in answered both with the same `published`, F-12 refused the second (as specified), and the pending creation ended the owner session. C1 failed on the refusal line. | The stand-in keeps `published` strictly increasing for every answer, not only for republishes. This is ADR-018 C-3. |

Both failures were caught by the criteria as written. F-12 behaved as specified.

## Out of scope (named so nobody reads them in)

- **Publish confirmation does not prove that a floodfill accepted the store.**
  The floodfill acknowledges before it checks: `NetDb.cpp`, "we must send reply
  back before this check".
- **Upstream publish verification for type 5 checks nothing.** It compares the
  router's own copy with itself (`Destination.cpp`, publishing-verification
  branch).
- **Both points belong to F-5.** Revocation proof uses the confirmation event,
  and the fix and its test come with F-5 (ADR-018, consequences). `elsrevoke`
  therefore proves the end-to-end effect with criterion 4, not router
  verification.
- **Padding buckets** are E-6. **Midnight republish** is a core requirement in
  Phase 4. **Time to effect and old copies at other floodfills** are E-5.

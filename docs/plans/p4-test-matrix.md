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
| S1 | both control channels answer `hello` v1 with exactly the fifteen operations (F-8, F-5, F-6; since patch 6 of WP3 also F-13, before it twelve; since fork patch `0035` `network.changed`) | — |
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
| P4 | `p4-router.log`: every patch of `i2pd-fork/patches/` applied (`Applying:` count = number of patch files) and the hook symbol present; since 2026-12-24 of every part ([ci-p4-parts.md](ci-p4-parts.md)) |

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

## WP3 — Transport with lanes (`crates/inim-transport`, `crates/inim-transport-api`)

WP3 comes in three patches (plan §5): **0** the ADR-025 types and the
`inim-i2cp` split, so that WP4 patch B1 and WP3 build on the same types;
**1** the transport of one profile on the stand (D05, AC-T-06 … AC-T-10, the
E-7 restarts at product level, re-resolution, `peer_key_mismatch`, the
revocation order of §7.9 B), with L1 patch 0022 (a remote's LeaseSet key
pinned to the statics A5 gave for it, on every role, and the new F-5 event
`outbound_refused`; ADR-025 amendment item 2); **2** lanes over WP4's placement (D09,
AC-T-31, at the first stand run with both, ADR-025). The criteria of each
patch are written here before its first run. Patch 1 is delivered in two
parts: **1a** the fork patch 0022 with its own `build-i2pd-fork` run, **1b**
the transport on the stand (`build-core`), which uses the fork with 0022.

### Patch 0 — the interface types (job `core`)

Criteria fixed on 2026-12-18, before the first run. No register row closes
with it.

| Row | Test | Pass criterion |
|---|---|---|
| T1 | `destination_from_public_parts` (`inim-i2cp`) | 256 random Destinations: `Destination::from_parts` of the compact form (signing key, identity X25519 key, padding block) rebuilds the 391 bytes and the hash `LocalKeys` builds; `compact()` gives the parts back; a Destination with one padding byte changed (four places) has no compact form |
| T2 | `remote_ref_is_the_local_destination` | the `RemoteRef` of a `DestKeys` has the Destination, hash, b33 (client auth), key-ring id of `LocalKeys`, and the public half of the LeaseSet key as its type-4 static |
| T3 | `keys_compare_and_need_one_x25519_key` | the same keys compare equal (A1 no-op), another LeaseSet key is other keys (A1 refused); no type-4 LeaseSet key or two give none (A1 refused) |
| T4 | `roles_and_order` | F-4 on for lanes only; light tunnels for enrollment and link; lanes 1 … 8 supported, 0 and 9 not (a discovery role, refused too, is gone since patch D10); A1 … A6 are state actions; A1, A2, A4, A5, A6 delay sends, A3 and A7 do not (decision 4); F-5 reasons mapped |
| T5 | `bounds_match_their_crates` · `debug_prints_no_secret` | `MAX_CLIENT_KEYS` = `inim_els::MAX_CLIENTS` (78), `MAX_DATAGRAM` = `inim_wire::FRAME_SIZE` (6 571); `Debug` of `DestKeys`, A1 and A5 shows no byte of a secret; `DestKeys` and A1 show the own Destination's address, A5 and `RemoteRef` no remote address or hash (spec §4 "Logging": no contact lists; ADR-025 decision 5) |

Also in job `msrv`: `inim-transport-api` builds on Rust 1.90, and
`inim-i2cp` builds without its feature `client` (no tokio).

**Met** in CI run 50238780248 (commit `7b595d8`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

### Patch 1a — fork patch 0022: remote keys pinned, `outbound_refused` (workflow `build-i2pd-fork`)

Criteria fixed on 2026-12-19, before the first run. No register row closes
with it (it serves AC-T-08 at product level in patch 1b).

With the session option `inim.pinRemoteKeys=true`, `GetRoutingSession` gives
no session, new or existing, to a remote Destination whose ECIES-X25519
static key is not among the static keys the key ring holds for that remote
(`keyring.set` field `static`); a refusal is counted and reported by the F-5
event `outbound_refused` {`remote`, `static`, `reason`}, which F-4's outbound
refusal of 0021 now also sends (`reason` `allowlist`). Unit test
`tests/test-outbound-pinned.cpp`, in-process, no network:

| Row | Pass criterion |
|---|---|
| Q1 | `inim.pinRemoteKeys`: off by default, on with `true`, off with `false` |
| Q2 | option off: a session whatever the key ring holds; no event, pin counter 0 (stock) |
| Q3 | on: the key-ring id used is `SHA256(sig type ‖ signing key)`, the one `inim-i2cp` computes (`keyring_id`) and `BlindedPublicKey::GetIdentHash`; the remote's key among its pinned keys → a session, no event |
| Q4 | on: the remote's LeaseSet key not pinned → no session (new or existing), nothing added to the session map, pin counter + 1 each time, F-4 counter unchanged; event {`remote` = the remote's identity hash, `static` = the refused key, `pinned`}; its pinned key still gets a session |
| Q5 | on: no key-ring entry, an empty key list, an entry removed by `RemoveKeyRingKey` → no session (fail closed), event `pinned` each |
| Q6 | on: an existing session to the key is not used once the key is no longer pinned (it stays in the map, not revoked); pinned again → used |
| Q7 | on, with the F-4 allowlist: a key off the allowlist → `allowlist` (0021's counter; checked first, pin counter unchanged); allowlisted but not pinned → `pinned`; allowlisted and pinned → a session |
| Q8 | on: a router (not a Destination) gets its session; an ElGamal Destination → none, event with an all-zero `static` |
| Q9 | control channel: `outbound_refused` is a subscribable name (eight names accepted; a repeated name → `bad_args`); the frame carries `t`, `ev`, `dest`, `seq`, `remote`, `static`, `reason`; a subscription without a list receives it too |

Evidence (workflow `build-i2pd-fork`, `ci-evidence.sh`): the line
`test-outbound-pinned: all checks passed` in both images (regular and
`-DINIM_TEST_HOOKS`, V2 ≥ 2); V4 the series `0001`–`0022` applied (22/22); V5
compile lines for `Garlic.cpp`, `Destination.cpp`, `InimControl.cpp`; every
other row of the run as before (V1–V10, the `e1` parts). The new event is
predicate-checked by every existing stand mode except `ev1`, whose
criterion 7 lists the allowed events; `ev1` sends to no remote, so it gets
none.

Also on the same commit, workflow `build-core`: job `p4-stand` builds its
router from the whole series, so from this commit on it carries 0022 (the
option is off in every existing stand row). `validation: C1-C9 ok` and
`P1-P6 ok` as before: the baseline for patch 1b.

**Met** in CI runs 50369181117 (`build-i2pd-fork`; job `e1/part4` of record
is its attempt 2) and 50369186993 (`build-core`), commit `55f4e40` (results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

### Patch 1b — `inim-transport` on the stand (job `core` and job `p4-stand`)

Criteria fixed on 2026-12-19, before the first run. Rows that close with
it: **AC-T-08** (product level: a node, its transport, the fork with
0022). Shown in part, closing later: AC-T-06 (authorized and unauthorized
here; revoked with the revocation patch 1c over WP4 patch B2's
`revoke_contact`), AC-T-10 (an unknown Destination dropped here; the
migration path of `card.update` with WP4 patch C), D05 (the router holds
the node's allowlist here; its removal on revocation in 1c), AC-T-11 (the
transport's part: Destination and authorization after router and core
restarts; MLS and outbox recovery with Phase 5).

The transport (`crates/inim-transport`): one task per local Destination,
each with its own I2CP and control-channel connection; its logic is a
sans-IO core. Every send looks the remote up by its b33 first (the
router's cache answers at once; otherwise a lookup by the blinded store
hash), so the router never looks a contact up by its identity hash (§7.10,
E-7 finding 3). Sessions get `inim.pinRemoteKeys=true` (patch 0022).

Without the stand (job `core`; unit tests in `crates/inim-transport`):

| Row | Test | Pass criterion |
|---|---|---|
| TU1 | `options_by_role` · `coordinator_prechecks` · `small_order_points_are_refused` | every role: `inim.requireClientAuthLeaseSet`, `inim.requireDatagramSender`, `inim.pinRemoteKeys` true, never replaced by a configured option; a lane: `inim.allowlist` with the applied keys as `inim.allowlist.key.nnn`; enrollment and link: F-4 off, 2 + 2 tunnels. A1: same keys no-op, other keys `OtherKeys`, discovery `RoleNotSupported`, no type-4 key `NoX25519Key`; an unknown `id` `UnknownId` (A2 unknown: no-op). The seven small-order points give a zero DH and are refused |
| TU2 | `connect_create_restore_up` | connect, CreateSession with the role's options, `subscribe`, state actions after the session; E5 up only after a LeaseSet was read back as taken |
| TU3 | `order_of_decision_4` | an A7 behind an A4 or A5 waits for its answer; an A7 behind an A3 goes at once; sends to one remote share one lookup |
| TU4 | `send_checks_in_order` | E8 `TooLarge`, E8 `UnknownRemote`, E2 before any lookup, lookup by b33, E6 when the resolved hash differs (nothing sent), a Datagram2 signed over the remote's hash, a failed lookup holds the remote off 5 s, a send while down dropped and counted |
| TU5 | `outbound_refused_is_e6_or_e2` | `outbound_refused` with a key off the remote's statics → E6 once per credential; its own key refused by `allowlist` → E2; another remote → nothing |
| TU6 | `versions_and_e3` | A3 ≤ the applied version ignored; E3 the highest version whose first LeaseSet's `published` ≤ the verified one, never lower; A4 ≤ applied answered without the router; E3 again after a reconnection |
| TU7 | `a_refused_leaseset` | a LeaseSet not taken is handed over once more with a newer `published`; refused again → E8 `LeaseSetRefused` (version) and E5 down; no older list then; a newer A3 publishes and E5 is up again |
| TU8 | `a3_keys_checked` | A3 with 79 keys → `TooManyKeys`; top bit, small order, a duplicate, the own LeaseSet key → `BadKey`; nothing published; 78 usable keys published |
| TU9 | `reconnection_applies_the_desired_state` | after a lost connection: E5 down, reconnect after the backoff, the applied allowlist in the new session's options, every credential set again before anything else, the A4 in flight run again (E4), E5 up after the LeaseSet |
| TU10 | `credentials_set_and_cleared` | A5 without a type-4 key → `NoX25519Key`, with more than 16 → `TooManyKeys`; A5 → `keyring.set` with the remote's key-ring id and statics; A6 → `keyring.remove`, E9 with `existed` and before − after; a send waiting for a lookup is dropped; A6 for a remote unknown here → E9 `existed: false` without the router; A4 on a role without F-4 → `NoAllowlist` |
| TU11 | `incoming_datagrams` | a Datagram2 for this Destination → E1 from the signer's hash; a Datagram3 → E1 from its hash; one signed for another Destination and a non-gzip payload dropped |
| TU12 | `republished_after_midnight` | a LeaseSet built before 00:00 UTC is followed by one built after it, without a request of the router |
| TU13 | `close_and_timeouts` | CreateSession refused → reconnect after the backoff; no answer in 15 s → lost; a send before the first session waits for it; A2 → DestroySession, E5 down, the task ends; a send after it → `UnknownId` |

On the stand (job `p4-stand`, a fresh stand of its own after WP2;
`crates/inim-transport/tests/stand.rs`, ignored by default): Alice on
`srv`, Bob and Carol on `cli`, each an `inim-node` with `inim-transport`;
every session's tunnels on the two floodfills (`explicitPeers`, two hops,
as E-7). Line format `WP3 TSn PASS|FAIL <facts>` in `p4-wp3.txt`. The
delivery limits after a restart (420 s) cover the frame layer's seventh
attempt (3 + 6 + … + 192 s = 381 s): the other side's router keeps using
its ratchet session with the restarted Destination's unchanged static key
until it may restart it (120 s in i2pd, E-7 finding 1).

| Row | Pass criterion | Limit |
|---|---|---|
| TS1 | Alice invites Bob, then Carol (one-time, auto-accept): the invitee uses it once Alice's enrollment Destination reported E3 for the client list holding it; established on both sides, and each pair's 1:1 group exists | E3 180 s; 420 s each |
| TS2 | one message each way Alice ↔ Bob and Alice ↔ Carol, each delivered once (AC-T-06 authorized) | 300 s each |
| TS3 | a Destination on `cli` that holds Bob's credential for Alice's lane but is no contact (AC-T-06 unauthorized, AC-T-10 unknown Destination): it resolves her lane and sends 3 Datagram2s; Alice's node gets none of them (no E1 from its hash), her router's `not_allowlisted` count grows; before it, her router's allowlist is on and holds as many keys as the node's allowlist of that lane (D05) | 30 s of sending + 20 s |
| TS4 | `srv` stopped with SIGTERM and started again: E5 down then up for each of Alice's lanes; Alice ↔ Bob delivered again (AC-T-11, the transport's part) | down 60 s, up 240 s, delivery 420 s |
| TS5 | `cli` stopped with SIGKILL and started again: the same for Bob's lanes | as TS4 |
| TS6 | Alice's core stopped and started (node and transport): E5 up from the node's full desired state; Alice ↔ Bob delivered again | 240 s, 420 s |
| TS7 | AC-T-08: Alice's core starts again holding a card of Carol that names another LeaseSet key than the one Carol publishes (her A5 for Carol and her lane's A4 carry that key); Alice sends to Carol: Alice's transport reports E6 for Carol's lane exactly once, Alice's node gets `PeerKeyMismatch`, her transport counted ≥ 1 `outbound_refused`, Carol receives nothing from Alice | up 240 s; E6 in 180 s, then 20 s |
| TS8 | over the whole run no `DatabaseLookup for <hash> received` of any of the profiles' Destinations in either floodfill's log (E-7 finding 3; §7.10), and the transports made b33 lookups | — |
| TS9 | no E8 in the run, no E2, no E6 outside TS7 | — |
| TS10 | every Destination reported up (E5) also got E3 | — |

Evidence: `crates/ci/core-evidence.sh` C1 lists the fifteen unit tests
(C2 counts them); `crates/ci/p4-evidence.sh` **P7**: `p4-wp3.txt` exactly
TS1 … TS10, each PASS; `p4-wp3-test.log` `stand_wp3 ... ok`, `1 passed`, no
FAILED; `p4-run.txt` the WP3 stand started in 1 or 2 attempts and `wp3
rc=0`. Job `msrv` also builds `inim-transport`'s library on Rust 1.90, and
its log `msrv.log` now goes to `ci-evidence` with job `core`'s evidence.

Publishing the evidence (`core-evidence.sh`, `p4-evidence.sh`, and
`i2pd-fork/scripts/ci-evidence.sh` from its next run on): before each
attempt the script looks for its own commit on `ci-evidence` (the message
names the commit, the job, the result and the job's time) and stops if it
is there; it pushes over HTTP/1.1, up to 8 attempts with a random part in
the wait. Found in run 50369181117 (patch 1a): `e1/part4`'s first push
reached GitHub (`cd3272a`), the client saw "HTTP/2 stream was not closed
cleanly", and the next five attempts were refused by the other parts'
pushes, so the job was red with its evidence published.

First CI run, 50457693488 (commit `6922db2`): not of record. Every row
passed (TS1 … TS10 PASS, `stand_wp3` 1 passed, `wp3 rc=0`), but P7 failed
on its own check `^test stand_wp3 \.\.\. ok$`: the test ran `e1-stand.sh
halt` / `relaunch` with the test's own output, so the script's lines came
between libtest's `test stand_wp3 ...` and its `ok`. The test now writes
that output to `wp3-stand-ctl.log` (copied to `ci-evidence`, a file, not a
pipe); P7 and every criterion above unchanged. The run of record is a run
on the commit with that fix.

**Met** in CI run 50471295504 (commit `c9cea70`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

### Patch 1c — revocation on the stand (job `p4-stand`)

Criteria fixed on 2026-12-19, before the first run. Spec §7.9 B (order of
E-5, typed result), ADR-025 (E4, E9 and E3 as the answers of a
revocation), WP4 patch B2's `Node::revoke_contact`. Rows that close with
it: **AC-T-06** (revoked: no new access; authorized and unauthorized by
patch 1b's TS2 and TS3), **AC-T-07** (an established two-way session),
**AC-T-09** (the other contacts), **AC-P4-D05** (the allowlist, core side:
given by the node, held by the router — TS3, after restarts TS4 … TS6 and
TU9 — and now its removal on revocation; a second lane's allowlist is
D09's, WP3 patch 2). The router's own refusal of a send to a revoked key
(I2CP `MessageStatus` 5) is E-5's (CI run 49534927143); on the product
path the transport refuses earlier (TS13).

The same test, `stand_wp3`, continues after TS10 with rows TS11 … TS17 on
the same stand and profiles. Bob is the contact revoked, Carol the other
contact in Alice's lane; "Bob's statics" are the statics of Bob's card at
Alice, "Bob's client key" the public key of Bob's credential for Alice's
lane (the same for Carol). The test records, per profile, every action it
hands the transport with its time (kind, Destination, version, remote).
The router's numbers come from the control channel's `status` of Alice's
lane (`ecies_sessions`, `allowlist.keys`, `drops.not_allowlisted`).

| Row | Pass criterion | Limit |
|---|---|---|
| TS11 | Alice's core stopped and started holding Carol's real card (TS7 undone): E5 up for each of Alice's lanes; one message each way Alice ↔ Bob, then Alice ↔ Carol, each delivered once | up 240 s; 420 s each |
| TS12 | AC-T-07, D05, §7.9 B: one message each way Alice ↔ Bob (a live two-way session), then Alice's node revokes Bob (`revoke_contact`). (a) In that flush the node hands Alice's lane exactly A4, A6 for Bob's lane, A3, in this order, nothing else for that lane; (b) the A4 holds no static of Bob's and every static of Carol's; the A3 not Bob's client key, Carol's, and one key fewer than the lane's A3 before; (c) E4 for that A4's version and E9 for Bob's lane with `existed: true` arrive, then E3 for a version ≥ that A3's; E4 ≤ E9 ≤ E3 in time; (d) sessions closed, counted: E4's and E9's `sessions_closed` together ≥ 1 and equal to the node's `sessions_closed`; the router's `ecies_sessions` lower after E9 than before the call; an E7 with reason `Revoked` for a static of Bob's; (e) the router's `allowlist.keys` after E4 equals the node's allowlist of the lane and is the count before less Bob's statics; (f) `RevocationChanged` for Bob exactly `Pending`, `Applied`, `RouterConfirmed` in this order; `RouterConfirmed` not before E3; the final status `router_confirmed` and `applied`, not `pending` | talk 300 s; E4 and E9 30 s; E3 180 s |
| TS13 | AC-T-07: after the revocation Alice's node refuses a message in her group with Bob (`AccessRevoked`) and hands no A7 to Bob's lane; an A7 to Bob's lane put straight into Alice's transport is refused, E8 action A7 `UnknownRemote`; Bob sends one message in that group: in the 180 s after the call (TS14 and TS15 run meanwhile) no E1 from Bob's lane at Alice's transport from 1 s after E4 on (amendment of 2026-12-20 below), the message not in Alice's node. The growth of Alice's router's `not_allowlisted` is reported, not a criterion | E8 5 s; 180 s |
| TS14 | AC-T-06 revoked: at least 5 s after TS12's E3, a new Destination on `cli` holding Bob's credential for Alice's lane looks her lane up by its b33 three times: each lookup fails (HostReply not 0: the LeaseSet at the floodfills has no entry for that credential); a new Destination on `cli` holding Carol's credential resolves the same b33 | 3 × 20 s; 60 s |
| TS15 | AC-T-09: after the revocation one message each way Alice ↔ Carol, each delivered once; no A6 for Carol's lane and no E7 `Revoked` for a static of Carol's since the call; Carol's statics in Alice's lane allowlist and her client key in its list (TS12's A4 and A3); TS14's Destination with Carol's credential resolved | 300 s |
| TS16 | §7.9 B.5: Alice's core stopped and started: E5 up for each lane; the actions handed for Alice's lane hold no A5 for Bob's lane, its A4 no static of Bob's, its A3 not his client key; the router's `allowlist.keys` equals the node's allowlist of the lane; `revocation_status(Bob)` still `router_confirmed`; one message each way Alice ↔ Carol delivered once. A6 for Bob's lane after the start is counted (none expected: its E9 came), not a criterion | up 240 s; 420 s |
| TS17 | the contract during TS11 … TS16: the only E8 is TS13's (Alice, A7 `UnknownRemote`); no E2; no E6; every Destination reported up since TS11 got E3 since TS11 | — |

Evidence: `crates/ci/p4-evidence.sh` **P7** now reads `p4-wp3.txt` as the
rows TS1 … TS17 in this order, TS1 … TS10 each PASS (as before), and keeps
its checks of `p4-wp3-test.log` and `p4-run.txt`; **P8**: TS11 … TS17 each
PASS. `validation: P1-P8 ok`.

**Met** in CI run 50507866518 (commit `532d722`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

**Amendment of 2026-12-20 (owner decision, with patch 2): TS13 counts
Bob's datagrams from 1 s after E4.** In a local run of patch 2 (TS1 …
TS22) one datagram of Bob's reached Alice's transport after E4 and failed
TS13. Alice's router's log shows it decrypted and bound (`I2CP: F-9:
datagram3 from … bound`) just before `allowlist.remove … ok`, and Bob's
next message dropped (`Garlic: Flags/static section AEAD verification
failed`); it did not reach Alice's node. The datagram comes over the I2CP
connection and E4 over the control connection, so their order at the
transport is not fixed: a datagram the router let through before the
removal can be seen after E4. Anything the router lets through after the
removal arrives within milliseconds on loopback, so a datagram seen 1 s or
more after E4 still fails the row. The row now prints the time of every
datagram from Bob after the call against E4.

**Correction of 2026-12-22 (L2, after CI run 50999359834; no criterion
changed): what the node hands "after the call" is counted by position, not
by time.** That run failed TS13 alone, with `a7_to_bob=1`. The tests counted
every action whose time, in whole milliseconds, was not before the call's.
The last datagram for Bob, the ACK of his message of TS12's talk, was
handed just before the call and carried the same millisecond. It was not
sent after the revocation: TS12 of the same run shows the flush after the
call as exactly `[A4, A6, A3]`; an A7 handed after that A6 would have been
refused, and TS17 counts one refusal in the whole run, the injected one;
Alice's router's log has the datagram leaving before `allowlist.remove …
ok`. The tests now take the number of actions handed so far just before the
call and look only at those after it (`acts_from`): TS13 (A7 to Bob's lane)
and TS15 (A6 for Carol's lane), and, for the same reason, WP4's SD8 (the
order at the blocked contact's lane) and SD10 (the actions of the revoked
link).

### Patch 2 — lanes (jobs `core` and `p4-stand`)

Criteria fixed on 2026-12-20, before the first run. ADR-023 (lanes),
ADR-025 as amended by the owner's decision of 2026-12-20 (E8 carries the
remote it concerns). Rows that close with it: **AC-P4-D09** (placement and
the card per lane: B1's EN8 on the simulated network and TS18; revocation
per lane: TS20; retirement: LN1, LN2, TS21; the cap: LN3) and **AC-T-31**
(TS18 … TS21; "the 79th peer" is the first peer past a full lane: on the
stand the test lane size is one key, as ADR-023 and the plan allow).

The node, as built for this patch: a lane other than lane 1 with no peer
(no contact placed in it, no imported invitation on it, no claim or link
request placed in it and not settled, no revocation on it short of
`router_confirmed` or `failed`) gets a closing time `close_at` = then +
`NodeOptions::lane_idle_s` (24 h; tests set less); the node checks its
lanes every 10 s; at its time a still empty lane is closed (A2) and its row
and keys are deleted (ADR-023 item 6, spec §9.3); a lane that gets a peer
again loses its closing time. A new lane takes the lowest free number
1 … 8. An auto-accepted request that finds every lane full stays pending
and is told (`EnrollRequest`); accepting it is refused `lanes_full`.

Unit rows (job `core`, C1 lists them):

| Row | Pass criterion | Test |
|---|---|---|
| TU14 | E8 names its remote: the transport's refusals of A5 (`NoX25519Key`, `TooManyKeys`, the router's refusal) carry the remote's hash, of A6 (the router's refusal) its `remote_hash`, of A7 (`UnknownId` on a closed Destination, `TooLarge`, `UnknownRemote`) the target, of A3 and A4 none; the coordinator's `UnknownId` the same way (A5, A6, A7 with it, A3 without) | `inim-transport` `remote_in_refusals`, `coordinator_prechecks` |
| TU15 (2026-12-25) | the router answers `unknown_dest` about a session that stands: E5 down, the session is opened again, and the A4, A5 or A6 in flight runs again, no E8; within a minute of that a second time: E8, the session stays | `a_session_the_router_does_not_know` |
| TU16 (2026-12-29) | A2 while the router is away or was never there (`a2_does_not_wait_for_the_router`): what waits for the router before it (A4, A5, a send) is given up, the keys are cleared, and the Destination ends at once |
| TU17 (2026-12-29) | the transport is dropped while there is no router and an A4 waits for one (`it_ends_with_the_transport`): the task ends. Before, the closed channel was read again and again and each time kept one more A2: a locked profile without a router took a whole core and 400 MB a second |
| LN1 | Alice (lane size 1, idle 60 s) with Bob in lane 1 and Carol in lane 2; Carol revoked with a publication delay of 6.5 s (her revocation is `router_confirmed` at least 6.5 s after the call): lane 2 stays open until 60 s after its revocation is `router_confirmed`, then the node hands A2 for it within 10 s more, its row and keys are gone and nothing more is handed for it; after Alice's restart no A1 for it; Alice ↔ Bob deliver; Bob revoked too: lane 1, empty, is still open 120 s later | `inim-node` `ln1_an_emptied_lane_closes` |
| LN2 | the closing time is kept and dropped: lane 2 emptied, Alice restarted 30 s later: lane 2 closes 60 s (+ at most 10 s) after it emptied, not 60 s after the restart; a lane that gets a peer before its time (a new contact placed in it) stays open, still open 120 s later | `inim-node` `ln2_closing_time_kept_and_dropped` |
| LN3 | the cap: lane size 1, eight contacts in lanes 1 … 8; a ninth request on an auto-accept invitation: no error out of the event, the request pending and told (`EnrollRequest`), accepting it refused `lanes_full`; an invitee whose eight lanes are full is refused `lanes_full` using an invitation; the contact of lane 3 revoked and lane 3 closed: the pending request is accepted into a new lane numbered 3 (A1 Lane 3), messages both ways | `inim-node` `ln3_cap_and_lane_numbers` |

Stand rows: `stand_wp3` continues after TS17 with TS18 … TS22. Dave, a
fourth profile on `cli`, is created with the others and started only at
TS18. "Lane 2" is the lane the node opens for Dave.

| Row | Pass criterion | Limit |
|---|---|---|
| TS18 | AC-T-31, D09: Alice's core stopped and started with a lane size of one key (lane 1 holds Carol: full) and a lane idle time of 60 s: E5 up for lane 1; Dave started; Alice invites Dave: the node opens lane 2 (A1 with role Lane 2 and a new id), E5 up and E3 for it; both established; Dave's card of Alice names lane 2 (its hash, its LeaseSet key as the only static); Alice's lane row for Dave is lane 2 and her credential for Dave's lane is given on lane 2 (A5 on lane 2's id); lane 2's A4 holds exactly Dave's statics; lane 1 got no A3 and no A4 since the enrollment began; the router: lane 2's `allowlist.keys` = Dave's statics, lane 1's = Carol's | up 240 s; enrollment 420 s |
| TS19 | both lanes, both ways: one message each way Alice ↔ Carol and Alice ↔ Dave, each delivered once; at Alice Dave's datagrams arrive on lane 2 and Carol's on lane 1; Alice's A7s to Dave's lane go on lane 2, to Carol's on lane 1 | 420 s each |
| TS20 | revocation in lane 2: Alice revokes Dave: the node hands A4, A6 (Dave's lane), A3 for lane 2, in this order, and no A3, A4, A5 or A6 for lane 1 until lane 2's E3 for that A3; lane 2's router `allowlist.keys` 0; lane 1's unchanged; `revocation_status(Dave)` `router_confirmed`; then one message each way Alice ↔ Carol delivered once | E3 180 s; 300 s |
| TS21 | retirement: lane 2, empty since TS20, closes: the node hands A2 for lane 2 at least 60 s and at most 90 s after Dave's revocation was confirmed; the router no longer knows lane 2 (`status` refused); Alice's node holds no lane 2; Alice's core stopped and started: no A1 for lane 2's id, E5 up for lane 1, one message each way Alice ↔ Carol | 90 s; up 240 s; 420 s |
| TS22 | the contract during TS18 … TS21: no E8, no E2, no E6; every Destination reported up since TS18 got E3 since TS18 | — |

Evidence: `p4-evidence.sh` **P7** reads the rows TS1 … TS22 in this order;
**P9**: TS18 … TS22 each PASS (`validation: P1-P9 ok`). `core-evidence.sh`
C1 lists the new unit tests.

**Met** in CI run 50534702140 (commit `13b8ccf`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

**Amendment of 2026-12-20 (owner decision, after CI run 50551344883 of
patch C2): in TS10, TS17 and TS22 a Destination the node itself closed is
not "up without E3".** The stand run of C2 failed TS17 with `Destinations
up without E3: ["alice 2"]`. `alice 2` is Alice's enrollment Destination:
its last invitation had closed at 23:33:02, so the node closes it 600 s
later (`ENROLL_CLOSE_S`). TS11 restarted Alice's core at 23:42:31; the node
opened that Destination again (its closing time was still ahead), the
router accepted its LeaseSet at 23:42:59, and at 23:43:02 the node closed
it by its time (A2; router: `Session 16360 destroyed`), before the router's
verification, which comes about 6 s after the acceptance (log of `srv`).
Its E3 at 23:42:15 came before TS11. Nothing of C2 is involved; the race
exists since patch 1c and depends only on where TS11's restart falls
against that window. The rule of the three rows: a Destination with an E5
up in the window counts as up without E3 when no E3 for it came in the
window, unless the node handed A2 for it after its last E5 up in the window;
those are printed apart (`closed by the node before E3: […]`), not counted.
A Destination the transport never published while it stayed open still
fails the rows. The rule has its own test, `up_without_e3_rule` in
`crates/inim-transport/tests/stand.rs` (job `core`, listed in C1): an id
closed by the node after its last up is excused; one closed and then up
again without E3, one with E3 only before the window, one up without
anything are not. The run of record for C2 is the first `p4-stand` run
after this amendment (same C2 code).

**Met** in CI run 50639384884 (TS10, TS17, TS22 PASS).

### Patch 3 — fork patches 0023 and 0024: a New Session taken once, sessions agreed on both sides (workflows `build-i2pd-fork` and `build-core`)

Criteria fixed on 2026-12-22, before the first CI run. No register row
closes with it (it serves AC-T-06, AC-T-07 and the times of every row after
a pause). Agreed by the two experts on 2026-12-22 (the first expert's
prototype, the second expert's review). Unit tests, in-process, no network,
the wall clock moved, in both images:

`tests/test-new-session-replay.cpp` (0023):

| Row | Pass criterion |
|---|---|
| RP1 | the same New Session again 1, 100, 121 and 290 s later: nothing delivered, the session it opened stays in the table, counted `replayed`; 310 s later: the same, counted `bad_time` |
| RP2 | 20 minutes, a message each way every 10 s, the old New Session replayed every 15 s: every message delivered, both over their first session, the replayed message never delivered again |
| RP3 | the sender's clock 290 s behind or 110 s ahead: taken; 310 s behind or 130 s ahead: not, no session, counted `bad_time` |
| RP4 | a payload that does not start with a DateTime block of 4 bytes is not recent; −300 … +120 s are, −301 and +121 s are not |
| RP5 | three New Sessions of one peer: each delivered, none counted |
| RP6 | their keys are held 410 s later and gone 430 s later (after the cleanup) |
| RP7 | a New Session of a key off the allowlist, or with an altered payload, leaves no key; the genuine one of the same ephemeral key is then taken |

`tests/test-ratchet-sync.cpp` (0024):

| Row | Pass criterion |
|---|---|
| SY1 | the side that opened a session owes a response to the New Session Reply: an empty message (nothing for the node) or any message; then the other side holds the session as established (not expired 300 s later) and owes nothing |
| SY2 | a reply never answered: the session is still there and takes a message 122 s later, and is gone after 152 s (replaced by patch 4's SY2) |
| SY3 | silence of 20, 60, 100, 130 and 300 s after the first exchange, then ten messages each way: every one delivered |
| SY4 | the same after two sessions opened at the same time, in both orders of arrival |
| SY5 | two sessions opened at the same time, then the revocation, by F-4 (allowlist on) and by F-1 (off): no message of either delivered, no session left |
| SY6 | allowlist off, revoked while our New Session is not answered: the reply is not taken (with it on: O4 of `test-allowlist-outbound`, unchanged) |
| SY7 | allowlist on, a session of a key not on it in the table: no message delivered, each counted `not_allowlisted`; the key added: delivered |
| SY8 | the end of the session that is not in the table leaves the one in it; its own end removes it |
| SY9 | the peer lost its session 30 s after it was made and opened a new one: its message arrives, ours over the old one does not; the key ring entry removed and set again, the key staying on the allowlist (A6, A5: the node's reset on `HELLO`): messages arrive both ways |
| SY10 | the same reset when the session the peer opened is established and in our table: a message each way every 5 s for 300 s, none lost; nothing more is sent over that session, and after 180 s it is not received over either; the key taken off the allowlist: it ends at once |

Stand row, at the end of `stand_wp3` (Alice on `srv`, Carol on `cli`):

| Row | Pass criterion | Limit |
|---|---|---|
| TS23 | after 135 s of silence Alice sends Carol a text; 60 s after it arrived Carol answers; 3 s after that arrived Alice sends another: each arrives within the limit | 30 s each |

TS15 (unchanged, limit 300 s) covers SY10 on the stand when the reset comes
late: 90 s in CI run 51050435965, 98 s in a local run before item 4 of 0024.

**Amendment of TS17, TS22 and SD11 (2026-12-22, L1, before the first CI run
of this patch): an E2 for a send the node handed before it changed the
allowlist does not count.** One local run of this patch
failed TS17 with `E2 1`, nothing refused by the router. The acknowledgement
of TS12's last message is handed to the transport just before the revocation;
if the allowlist changes while the lookup of that send runs, the transport
answers E2, as ADR-025 says (amendment item 2). Seen again in one of three
runs with the processor kept busy during TS11 … TS13: `alice 1`, handed
before the allowlist changed. The rule: an E2 of a Destination for a
remote whose last A7 was handed before the last A4 of that Destination (by
the order they were handed in) is printed apart, `handed before the allowlist
changed: […]`; an E2 for an A7 handed after the A4 still fails the rows. Its
own test: `sends_refused_rule` in `crates/inim-transport/tests/stand.rs` (job
`core`, listed in C1).

Evidence: `ci-evidence.sh` **V2**: `test-new-session-replay` and
`test-ratchet-sync` `all checks passed` in both images; V1 and V4 the series
`0001` … `0024` applied; every other row of that run as before.
`p4-evidence.sh` **P7** reads the rows TS1 … TS23 in this order, **P9**
TS18 … TS23 each PASS (`validation: P1-P13 ok`).

**Met** in CI runs [51283534343](https://github.com/kidulinim/inim/actions/runs/51283534343)
(`build-i2pd-fork`) and
[51283528931](https://github.com/kidulinim/inim/actions/runs/51283528931)
(`build-core`), both on `5ce10ac` (results: [p4-results.md](p4-results.md)):
RP1 … RP7 and SY1 … SY10 in both images, TS23 PASS, every other row of both
runs PASS. No criterion changed after its first CI run.

### Patch 4 — fork patch 0025: an unanswered session is received over, not sent over, after 15 s (workflows `build-i2pd-fork` and `build-core`)

Criteria fixed on 2026-12-23, before the first CI run. No register row
closes with it. It corrects item 1 of 0024: a session whose New Session Reply
was not answered was sent over for 150 s, although the peer can read only the
first 12 replies ([p4-results.md](p4-results.md), WP3 patch 4). Unit tests,
in-process, no network, the wall clock moved, in both images:

`tests/test-ratchet-sync.cpp` (0025; SY1 and SY3 … SY10 as in patch 3, the
sessions now those `GetRoutingSession` gives):

| Row | Pass criterion |
|---|---|
| SY2 | (replaces patch 3's) a reply never answered: 17 s later the session is not in the table and not given for sending, and a message we send first goes over a session of our own and arrives; 122 s later a message of the peer over the first session is taken, and that session is the one in use again, both ways, 300 s later too; with no message over it its tags are gone after 182 s |
| SY11 | the first 20 replies lost: 17 s later the peer's next New Session is taken, and from then on 20 messages each way arrive, with no cleanup in between |
| SY12 | the first reply arrives only after the peer has opened a second session: what the peer sends over the first is taken; the first is in use unless the second is established by then; `session_up` and `session_down` (F-5) match the sessions in the table at every step |
| SY13 | the allowlist turned on without the peer's key while its unanswered session is out of the table: its message over that session is not delivered, counted `not_allowlisted`, and the session is not put back |

Stand rows: none new; TS15 and TS23, and every other row, as before.

Evidence: `ci-evidence.sh` **V2**: `test-ratchet-sync: all checks passed` in
both images; V1 and V4 the series `0001` … `0025` applied; every other row of
that run as before. `p4-evidence.sh` P1–P13 as before.

### Patch 5 — the fork's base: i2pd-hardened 3.0.0.1-hardened2 (workflows `build-i2pd-fork` and `build-core`)

Criteria BU1 … BU5 fixed on 2026-12-24, before the first CI run:
[i2pd-base-3.0.0.1.md](i2pd-base-3.0.0.1.md). No register row closes with it
and no row of this file changes: TS1 … TS23, SD1 … SD11, RD1 … RD9 and
NE1 … NE7 as they are, on the new router.

**Met** in CI runs [51476346084](https://github.com/kidulinim/inim/actions/runs/51476346084)
(`build-i2pd-fork`) and
[51476331883](https://github.com/kidulinim/inim/actions/runs/51476331883)
(`build-core`), both on `d9a89d4`; no criterion changed after its first CI
run.

### Patch 6 — fork patches 0026 … 0030: F-13, no lookup by an identity hash, tunnels and queues (workflows `build-i2pd-fork` and `build-core`)

Criteria fixed on 2026-12-24, before the first CI run:
[f13-netdb.md](f13-netdb.md) §8. Unit tests in both images: OH1 … OH6
(`0026`), TP1 … TP4 (`0027`), QW1 … QW4 (`0028`), ND1 … ND19 (`0029`),
LR1 (`0030`); stand
modes `nd1` (S0 … S11) and `nh1` (H0 … H5), both in part 5 of the job `e1`,
35 modes now. No register row closes with it. Of this file only S1 changes:
`hello` lists fourteen operations.

**Met** in CI runs [51544051631](https://github.com/kidulinim/inim/actions/runs/51544051631)
(`build-i2pd-fork`: V1 … V10 ok, all 35 modes at the first attempt) and
[51544035948](https://github.com/kidulinim/inim/actions/runs/51544035948)
(`build-core`: C1 … C9, P1 … P13 ok), both on `d581f13`; no criterion changed
after its first CI run.

### Patch 7 — the request box over real routers: A8, A9, E10, E11 (workflow `build-core`)

Criteria fixed on 2026-12-24, before the first CI run. Design:
[p4-box-transport.md](p4-box-transport.md). No register row closes with it:
AC-P4-D10 and AC-T-32 need WP4 patch D10.2. The fork does not change.

**Without the stand** (job `core`). The rows NB run the real transport
against `tests/fake_router` — the control channel's `hello`, `netdb.put` and
`netdb.get` with two floodfills of each kind behind them — on a clock of the
test's own; NU11 and NU12 run two `inimd` against it.

| Row | Pass criterion | Test |
|---|---|---|
| W9 | five records (today's; the last slot on the day after a leap day; one of 14 minutes; a payload of 100 bytes in the last second there is; an empty one) are byte for byte what the code builds; each opens with its slot and day; `crates/ci/box-record-vectors.py`, written from ADR-024, the I2P specifications and the RFCs, makes the same seeds, keys, hashes, layers and signatures and refuses the twelve wrong ones, each for the reason it names (`ALL OK n=17`) | `w9_box_record_vectors` |
| W10 | a record signed with one day's key whose `published` lies nine days later opens by the day of the key and by no other; another slot's key and other days open nothing; well signed offline keys are refused; the slot's key is the one of a Destination with that seed; two records of the same payload share the header alone; a payload too long for a LeaseSet and a day beyond `published` are refused; `Debug` shows a length at most | `w10_records_of_others` |
| U3 | `netdb.put` and `netdb.get` as the router takes them; parts in any order, one with eight copies of 4 096 bytes, an event between them; every `end`, and one no version knows; refused after a part: the part counts; a part of another request is a protocol error | `netdb_operations` |
| NB1 | A8 reaches the router as one record of 3 991 bytes that opens with the slot's key of the day of `published`, with the payload, term, kind and number of floodfills given; E10 has the router's `sent` | `nb1_publish` |
| NB2 | A9 asks for the slots' hashes of its day, in the order of the seeds; one E11 for each as the router answers; every copy that opens, two different ones for one slot, one of another length too; three that do not open are neither copies nor "none" | `nb2_fetch` |
| NB3 | after each of thirteen ends (done, the four others and an unknown one, two refusals, the connection lost at once and after three slots, rubbish after five, answers for a foreign key and one slot twice, silence): exactly one E11 for each of eight seeds, those answered with their numbers, the others zeros, at once — after 62 s for silence —, and the one counter; the same for E10 after four | `nb3_every_end` |
| NB4 | without a router zeros after 22 … 24 s; a router that comes after 10 s carries it out; one that goes in the middle: zeros within a second; a socket nobody answers on: zeros within 24 s | `nb4_no_router` |
| NB5 | thirty at once, 10 s each: never more than eight connections, the first 24 carried out, in order, six zeros after 24 s; begun at the last moment and never answered: zeros before the node's 90 s | `nb5_many_at_once` |
| NB6 | one that is never answered does not hold up two others | `nb6_side_by_side` |
| NB7 | ten actions the router would refuse, or that would make a record of another length: zeros at once, the router hears nothing | `nb7_not_well_formed` |
| NB8 | the transport dropped: every connection is closed within a second; a Destination without I2CP does not matter | `nb8_the_end` |
| NB9 | neither a seed nor a slot's hash in `Debug` of actions, events, transport and keys, nor in the counters | `nb9_nothing_shown` |
| NB10 | an E10 comes after its end is counted, 500 times on several threads (2026-12-25: TN6 read the counter first in run [51779817470](https://github.com/kidulinim/inim/actions/runs/51779817470); nothing was wrong on the wire) | `nb10_counted_before_told` |
| NU10 | without a network: `box.reading` `off` at first, its three settings, `box.screen` and `box.npub_copied`; `search.start` with 30 days as the default, `placing`, in `search.list` and not in `invite.list`; a second one for the same npub replaces the first; `search.now`, `search.withdraw`, both `no_open_search` for one that is over; a blocked npub's search ends; the refusals `own_npub`, `search_lifetime` (0, 365 days and a second), `text_too_long`, `blocked`; six malformed calls `invalid_params`; `describe` lists the seven; `locked` while locked; all of it kept over a restart | `nu10_search_and_box_methods` |
| NU11 | Bob looks for Alice: his request is in her box, nobody reads it; she switches `box.reading` to `daily` and it is in her `requests.list` with id, npub, `by_npub`, name and note (untrusted) and in the event `box.requests`; `search.list` says `kept` within 180 s, and the request lies in today's and the next seven days' slots of i2pd's floodfills and in one of Java's; every record has 3 991 bytes and opens with a slot's key; no zeros, no step errors | `nu11_nu12_request_through_the_box` |
| NU12 | Bob withdraws: within 240 s no cell is left in any slot of i2pd's floodfills; Alice switches her box off: it is not read again, on the screen or not | the same |
| NU13 | `inim search start`, `list`, `now`, `withdraw`, `inim box reading`, `watch`, `--stop`: what they print, a box that is off says so, the node's refusals with exit 1 | `nu13_cli_search_and_box` |

**On the stand** (job `p4-stand`). W11 with W6 and W7 (`live_against_i2pd`,
P5): records for today, in a week and in 430 days, sealed by `inim-els`: i2pd's
code finds the signature good, the key the slot's of that day, the hash the
same, and reads the payload with its own HKDF and ChaCha20; a changed byte
fails the signature; records signed by i2pd's code open in `inim-els`.

Rows TN on WP3's stand after `stand_wp3` (`crates/inim-transport/tests/stand_netdb.rs`,
test `stand_wp3n`): a transport on `srv` and one on `cli`, no node, the box
of a random npub, records as the core puts them (23:00 UTC of their day,
18.2 h). Before the rows both routers are asked until each reaches both
floodfills (at most 300 s; not a row).

| Row | Pass criterion |
|---|---|
| TN1 | A8 on `srv` for today: E10 `sent` 2 |
| TN2 | A9 on `cli` for the eight slots: eight E11; the one slot with one copy, the same `published` and bytes, `asked` 2, none 0; seven with no copy, `asked` 2, none 2 |
| TN3 | a later record takes its place on both floodfills, an earlier one does not |
| TN4 | a record for the day in seven days is read under that day, not under today |
| TN5 | a record of another length put by somebody else is passed on as it is; one with a wrong signature is no copy |
| TN6 | kind `java`, of which the stand has none: E10 0, eight E11 of zeros, both ends `no_floodfills` (the end of an E11 is counted after its last slot was told, so the row waits for the counter, 5 s at most; found by the third expert) |
| TN7 | four A8 and eight A9 handed over at once: each answered once within 90 s, none `busy`, the four records then on both floodfills |
| TN8 | `cli` killed: an A9 is answered with zeros within 26 s; `cli` started again: the record is read within 300 s |

Rows NE8 and NE9 on WP5b's stand after `stand_wp5c`
(`crates/inimd/tests/e2e_box.rs`, test `stand_wp5d`), fresh profiles, Alice's
`inimd` attached to `srv`, Bob's to `cli`, the options of NE1 … NE5:

| Row | Pass criterion | Limit |
|---|---|---|
| NE8 | Alice's box is `off` at first; she switches it to `daily`; Bob, who has her npub and nothing else, looks for her (`search.start` with name and note, `placing`); she looks at her requests (`box.screen`): his is there as he wrote it; when it is on all its days (his `search.list`: `kept`) she accepts; both get `enrollment.established` and one 1:1 conversation; a text each way arrives exactly once; his search is `found`, no request waits, `invite.list` is empty | the request 300 s from the search, on all its days 300 s from it; contacts 600 s, conversation 300 s, texts 300 s |
| NE9 | Bob's node says the request is wiped; read by a stranger through `netdb.get`, no slot of today and the seven days ahead has a cell left in its newest record, and at least the eight records it was in are there; `step_errors` 0 on both; both `inimd` stop with exit 0 | wiped 420 s |

Evidence: `core-evidence.sh` C1 lists the tests of the rows W9, W10, U3,
NB1 … NB10 and NU10 … NU13. `p4-evidence.sh` **P14**: `p4-wp3n.txt` exactly
TN1 … TN8 in this order, each PASS; `stand_wp3n ... ok`, `1 passed`, no
FAILED; `wp3n rc=0`. **P15**: `p4-wp5d.txt` exactly NE8, NE9, each PASS;
`stand_wp5d ... ok`, `1 passed`, no FAILED; `wp5d rc=0` (`validation: P1-P15
ok`).

**Met** in CI run [51602249037](https://github.com/kidulinim/inim/actions/runs/51602249037)
(`build-core`) on `a624338`: C1 … C9 (356 tests), P1 … P15 ok, every stand at
its first attempt; no criterion changed after its first CI run.

### The stand and UTC midnight (2026-12-24)

No criterion changes. A local run of `p4-stand.sh` had SD4 FAIL because it
crossed UTC midnight: an Encrypted LeaseSet ends with its UTC day, floodfills
drop it 51 s before that (ADR-018, fact 8), and SD4's lookups fell into those
51 s. The `e1` modes have a guard for
this since run 47712375941; `p4-stand.sh` now has one too: WP1, WP3, WP4 and
WP5b do not start when midnight would fall into them, but at 00:00:30 UTC
(`<part>_midnight_guard wait_s=N` in `p4-run.txt`).

SD8 failed in the same run for another reason, for its author to know. The 23
made-up requesters of SD8 … SD10 open their Destinations at once; a router
drops tunnel build messages of one neighbour beyond six in half a second
(`MAX_NUM_THROTTLED_TUNNEL_BUILD_MESSAGES`, the same in i2pd 2.61.0 and 3.0),
and on four routers that burst also cost Alice's first link its new tunnel,
so its LeaseSet ended 15 s before the next one. SD4's longer way had moved
the burst into the half minute in which that link renews.

### NE8 and a yes that comes early (2026-12-27)

Run [52123303624](https://github.com/kidulinim/inim/actions/runs/52123303624)
(`d8f0c42`) had NE9 FAIL alone: nothing of the request was left, as it must be,
but there were six records to look into and the row asks for eight.

Bob puts his request on eight days, three at a time, for about a minute. Alice
looks every two minutes at a moment of her own. In the sixteen runs before she
found it with her second look, 121 to 122 s after he began. In this one it was
the first, after 6.5 s; the test said yes at once, 17 s later they had each
other, and the search ended with three of the eight days written. The program
was right: it writes no more days for somebody who is found, and wipes those it
wrote. Now she says yes when the request is on all its days. What comes of a
search that ends while it is still being placed is BK4's (`inim-node`,
`tests/keeper.rs`), at every 1.7 s of the first minute.

On the stand, her first look put off by some seconds so that it finds him:

| Test | First look | Found after | Records | |
|---|---|---|---|---|
| before | 8 s | 9.0 s | 12, contacts took 28.7 s | PASS by luck |
| now | 8 s | 9.0 s | 16 | PASS |
| now | 4 s | 5.0 s | 16 | PASS |
| now | at once | 121.0 s | 16 | PASS |

### TN5 and the last hour of a day (2026-12-27)

No criterion changes. Run
[52020755074](https://github.com/kidulinim/inim/actions/runs/52020755074)
(`194f291`) had TN5 FAIL alone: both floodfills took the record and had none a
second later. TN5 dates its record 23:00 UTC of its day, as the core does, but
gave it ten minutes where the core gives 18.2 h. From 23:10 UTC on it had run
out before it was put, and a floodfill has no record that has run out. The row
came at 23:23; none of the fifteen runs with these rows before came to it
between 23:10 and midnight. Now it has the longest term as the others have, the
one with the wrong signature too: it was no copy after 23:10 for the wrong
reason.

`stand_wp3n` with the clock of all its programs set to another time:

| Clock at the start | TN5 before | now |
|---|---|---|
| 23:15 UTC | FAIL, `read [0:0/2/2 1:0/2/2]` as in the run | eight rows PASS |
| 00:03 UTC | | eight rows PASS |

### LN4 and the shared stand code (2026-12-21, with WP4 patch D's stand wiring)

Criteria fixed on 2026-12-21, before the first run of this patch.

**LN4.** The second expert found, with C2b's OF7, that an idle node is
woken only by `next_wake`, which holds no lane check of its own: a lane
freed with no answer to follow would wait for an unrelated wake. Checked for
every path that frees a lane in enrollment and revocation: each ends in an
A3 or A4 of that lane (the bootstrap key or the peer leaves its client list
and allowlist), and its E3 or E4 syncs the lanes; only C2b's offer slot has
no key in the lists, and C2b calls the check itself. LN4 holds one such
path to it; the rule is written at `sync_lanes`. No code changed.

| Row | Pass criterion | Test |
|---|---|---|
| LN4 | Bob (lane size one key, `lane_idle_s` 60) has Dan in lane 1; Carol uses Alice's one-time invitation first; Bob's request on it goes into a new lane 2 and is never answered; when Bob gives it up (state `rejected`, within 4 h) he hands A3 and A4 for lane 2; lane 2 is not closed before 60 s after that and is closed (A2) within 10 s after; its row and keys are deleted, lane 1 kept, `lane_retired` 1, no E8. Report line `LN4 ` | `inim-node` `ln4_a_lane_freed_by_an_ended_request_closes` |

**The shared stand code.** What `stand.rs` and WP4 patch D2's
`stand_wp4.rs` both use moves to `crates/inim-transport/tests/stand_support/mod.rs`:
the profile (an `inim-node` with `inim-transport`) and its methods, the
recorded actions and events, `run_until`, `talk`, `enroll`, the stand's
control (`stand(log, …)`: `wp3-stand-ctl.log`, `wp4-stand-ctl.log`), the
session options (`stand_options`) and configuration (`config`) of the
stand, the rows (`Rows::new("WP3")`, `write("p4-wp3.txt")`), `Mallory`,
`up_without_e3` and the contract over a window (`Contract::of(ps, since)`:
E8, E2, E6, up without E3, closed by the node). TS17 and TS22 compute their
contract with it, with the same row text; no row's criterion changes. The
crate's dev-dependency on `inim-node` takes the feature `sim` (D2's test
hooks; nothing of it runs unless called).

Evidence: `core-evidence.sh` C1 lists `ln4_a_lane_freed_by_an_ended_request_closes`,
C8 requires the line `LN4 `; the stand rows as before (P7 … P9).

**Met** in CI run [50677619074](https://github.com/kidulinim/inim/actions/runs/50677619074)
(commit `f280e31`; results: [p4-results.md](p4-results.md)): LN4 ok and its
report line (C1–C9 ok, 252 tests); TS1 … TS22 PASS on the split `stand.rs`,
TS17 and TS22 through `Contract` with the same text (P1–P11 ok). No
criterion changed after its first run.

## WP4 — Contact establishment (`crates/inim-node`, `crates/inim-wire`)

Fixed before the first CI run of each WP4 patch. Plan:
[p4-plan.md](p4-plan.md) §5 WP4 (patches A, B1, B2, C1, C2, D). Where WP4's
register rows close is the owner's decision D10 (2026-12-18): AC-T-01 with
the formats (patch A); D01, D02, AC-T-02, AC-T-03 on the simulated network
(patch B1; the register marks them "verified on the simulated network");
AC-T-04 after one stand scenario with the inviter's core restarted during an
enrollment; D03, D04, D06, D08, AC-T-05, AC-T-30 only on the stand over WP3
(patch D). A stand run that later finds a fault in a row closed on the
simulated network reopens that row.

### Patch A — wire formats frozen (job `core`)

ADR-005 "Wire formats (frozen)", ADR-025. Code: `crates/inim-wire`
(`contact`, `text`). Test data: deterministic test identities; the
Destinations are built by `inim-i2cp`'s own key code (`LocalKeys::from_parts`),
so hash, b33 and key-ring id are i2pd's; KeyPackages are opaque test bytes
(the engine validates real ones in patch B1). Closes **AC-T-01** at the
object level (D10).

| Row | Register | Test | Pass criterion |
|---|---|---|---|
| N1 | AC-T-01 | `n1_contact_codec` | ContactCard, Invitation (one-time with and without auto-accept, link with and without expiry), `ENROLL_REQ` and `ENROLL_RESP` bodies (accepted, consumed, expired), `inim.transport.rotate.v1` (new key, applied), `inim.transport.offer.v1`, `inim.card.update.v1` decode to their fields and re-encode to the same bytes (ADR-003 canonical form; the app payloads also through their base64url content); the encoders refuse an invalid object too (no LeaseSet key, a one-time invitation without expiry, a refused code point in a note); `Debug` of an Invitation and a request prints neither secret key nor the unverified name; the X25519 public-key rule: the seven keys of small order (libsodium's blocklist) and their top-bit twins are unusable, 256 real public keys are usable and unusable with the top bit set; at least 80 decode-stage refusals with their category: non-canonical CBOR (non-shortest integer, trailing byte, indefinite map), `v` ≠ 1 (`protocol_mismatch`, checked before the keys), a missing or unknown key at any level, a wrong length of every fixed-size field, a wrong type, an all-zero key, an unusable X25519 public key (top bit set, u = 1, a point of order 8) as `kb`, as the `k` of an offer and of a rotation, and as a type-4 LeaseSet key, LeaseSet keys (`x`) empty, five, unsorted, duplicate type, without type 4, type above 65 535, features empty, unsorted, duplicate, upper case, over 32 bytes, the mode rules (once without `e`, link with `h` = 1, `m` and `h` out of range), `ENROLL_RESP` `c` not matching `s` or not the inviter's, a KeyPackage of 0 or 4 097 bytes, rotate `k` not matching `s`, `q` = 0, text-rule violations in `nm` and `nt` including hidden tag text and a chain of variation selectors (`text`), an Invitation over 1 024 bytes (`too_large`, before decoding) |
| N2 | AC-T-01 | `n2_contact_signatures` | every signed object verifies and its digest is `SHA-256(domain ‖ CBOR of the map without sig)` recomputed by the test; the signer of a request is its card's npub, of a response its `n`; signing with a key other than the object's npub is refused; **every single-bit flip** of a card, an invitation and a request that still decodes (at least 1 000 of them) fails verification; at least 15 signature refusals: flipped `sig`, a field changed under the old `sig`, a domain swap (a card signed as an invitation, a request signed as a card), another signer, a card of another npub inside a request, a nested card's flipped `sig`, `s` out of range |
| N3 | AC-T-01 | `n3_contact_vectors` | `crates/inim-wire/vectors/contact.v1.json` regenerated by the code equals the committed file; every committed valid, refused and validity vector and every URI case gives its stated category in Rust; `crates/ci/contact-vectors.py` (independent, standard-library Python: its own CBOR, BIP-340 from the BIP, the Destination layout of ADR-005) prints `ALL OK`: the published BIP-340 vectors pass (signing and verification), every account's npub, every Destination's 391 bytes, hash, b32, b33 and key-ring id from the compact form, every valid object's fields, canonical bytes, digest, signer and **reproduced signature** (all-zero auxiliary randomness), the payloads' d tags and contents, the request/response bindings (`i`, `n`, `dh` = the invitation Destination's hash, `q` = SHA-256 of the request bytes), the SAS codes, the URI cases, the text cases and the category of every refused and validity vector |
| N4 | **AC-T-01** | `n4_validity` | valid card, one-time invitation (ask and auto-accept), link (with and without expiry) and request accepted; tampered ones rejected (`signature`); expired ones rejected (`expired`): a one-time invitation 61 s after `e` (accepted at 60 s), a link with an owner-set expiry 61 s after it; a link without expiry accepted ten years on; `created_at` 601 s ahead rejected (`future`, accepted at 600 s); a one-time invitation expiring more than 7 days + 60 s ahead rejected (`future`, accepted at exactly that); a request and an updated card created in the future rejected |
| N5 | — | `n5_contact_fuzz` | 200 000 seeded random and mutated inputs (byte changes, bit flips, insertions, truncations of valid encodings) through all seven decoders and, every 16th, the URI parser: no panic; every accepted input re-encodes to itself (never a non-canonical one) |
| N6 | AC-T-01 | `n6_invitation_uri` | base64url round-trips every length 1 … 63 and refuses the empty text; the fixtures' invitation URIs parse back; refused: `=` padding, the standard alphabet (`+`), another path or an upper-case scheme, a trailing space, a line break inside, the empty URI, a length of 1 mod 4, a last character with unused bits set (`uri`), more than 1 366 characters (`too_large`), base64url of something that is not CBOR (`cbor`); the sizes of a one-time and a link invitation are reported (`p3-report.txt`, line `N6 sizes`) |
| N7 | AC-T-01 (`name` of the Invitation) | `n7_text_rules` | the text rule (ADR-005 "Text fields"): 37 texts give the stated result — accepted: Latin, Cyrillic, Arabic, Persian with ZWNJ, an emoji with ZWJ, 64 characters, 64 four-byte characters (256 bytes), a note with line feeds, 256 characters, 1 024 bytes, the flags of England and Wales (tag sequences), an emoji with VS16, an ideographic variant (VS17); refused: RLM, LRM, ALM, RLO, isolates, line and paragraph separators, LF in a name, CR, TAB, DEL, a C1 control, 65 / 257 characters, empty, tag text after a name ("ASCII smuggling"), tags without the black flag, a subdivision flag that is not one of the three recommended, flag tags without the cancel tag (at the end, and followed by a letter), two selectors in a row in a name and three in a note; the sender's cleaning removes tag text but keeps a recommended flag and the first of chained selectors; the sender's cleaning removes exactly the refused code points and leaves a text the receiver accepts unless nothing is left or it is still too long |

Evidence: `crates/ci/core-evidence.sh` C1 lists the seven test names (C2
counts them); C8 requires the `N6 sizes` line in `p3-report.txt`. The MSRV job
builds `inim-wire` with its new dependency (`k256`, already locked) on
Rust 1.90.

**Met** in CI run 50192144451 (commit `7abaac1`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

### Patch B1 — one-time invitations on the simulated network (job `core`)

Criteria fixed on 2026-12-18, before the first run. ADR-005 (protocol,
state machines), ADR-025 (the node emits A1 … A7 and takes E1 … E9; the
simulated network implements the contract), ADR-023 items 1–3 (placement),
migration `0004`. Code: `crates/inim-node` (`node/dests.rs`,
`node/enroll.rs`, `db/enroll.rs`, `sim.rs`), `crates/inim-core/migrations/0004_contacts.sql`.
Test file `crates/inim-node/tests/enrollment.rs`; nodes of
`SimNet::unpaired` know nobody, so every contact comes from enrollment and
every datagram between them passes every check of the contract (the
Phase 3 tests keep their pairs by hash alias, unchanged). The KeyPackages
are real (the engine's), validated by the engine. Closes **AC-P4-D01,
AC-P4-D02, AC-T-02, AC-T-03 on the simulated network** (owner decision
D10: the register marks them so, and a stand run that later finds a fault
in one of them reopens it); **AC-T-04** keeps NOT STARTED: its simulated
part (EN6) passes here, the row closes after the stand scenario with the
inviter's core restarted during an enrollment (patch D).

| Row | Register | Test | Pass criterion |
|---|---|---|---|
| EN1 | **AC-P4-D01**, **AC-P4-D02** | `en1_one_time_invitation` | a one-time invitation (auto-accept, a name hint with an RLM) is created: its URI starts `inim://i/`, at most 1 366 characters; its name hint is cleaned before signing; it names the enrollment Destination (hash equal to the session's) and carries no 8-byte window of the inviter's lane hash, signing key or LeaseSet key; the enrollment Destination's published list is exactly `ik_pub`; the preview tells the one-time mode, the npub and the policy. The invitee uses it and both reach `established`: the request (signed by the invitee, its card verified) leaves the invitee's lane 1 for the enrollment Destination, its card names that lane (hash, the lane's LeaseSet key as the only static, the npub); the response (signed by the inviter) leaves the enrollment Destination, its card names the inviter's lane 1; every enrollment unit (requests, responses and their `ACK`s) is a Datagram2; each is the other's only contact; the inviter's lane 1 publishes exactly `kBA_pub`, the invitee's exactly `kAB_pub`, the inviter's allowlist and key ring hold exactly the invitee's lane; one message each way delivered once; the SAS is the same 6 digits on both sides; 120 s later the invitee's allowlist and key ring hold only the inviter's lane (the enrollment Destination gone from them) and the enrollment Destination's list and key ring are empty; 700 s later the enrollment Destination is closed (A2); no E8, no E2, no E6, no lookup with a key off a list. Report line `EN1 ` |
| EN2 | **AC-P4-D02** | `en2_ask_accept_reject` | `ask`: the request is acknowledged (invitee `acknowledged`), the inviter gets `EnrollRequest` with the invitee's npub, `enrollment_requests` shows the name without its RLM and the note with its line feed; for 120 s no `ENROLL_RESP` leaves; after `accept_request` both reach `established`, messages each way. A second invitation is rejected: the request is deleted (claim gone, no request listed), no `ENROLL_RESP` leaves, the invitation stays `outstanding`; after the invitation's expiry + 1 h the requester is `rejected` (`EnrollmentFailed` `timeout`) with its lane's list, allowlist and key ring empty again; the invitation `expired`; no contact. No E8, E2, E6. Report line `EN2 ` |
| EN3 | **AC-P4-D02** | `en3_expired_and_tampered` | refused before anything is stored or sent (no datagram, no `invite_in` row): an invitation 61 s past its expiry (`invitation_expired`), a URI with one character changed (`invitation_invalid`), the own invitation (`own_invitation`), a link invitation (the preview says link; `link_not_supported` until patch B2). A request pending (`ask`) when its invitation expires is answered `expired` (invitee `expired`, `EnrollmentFailed` `expired`, its lane restored; the invitation `expired`). A request cut off from the inviter until after the expiry reaches nothing afterwards (the invitation's key off the list) and ends `rejected` at its bootstrap expiry, restored; no claim, no contact on either side. No E8, E2, E6. Report line `EN3 ` |
| EN4 | **AC-T-02** | `en4_reuse_after_consumption` | after the first user's acceptance: a second user in the window before the cleanup (the response waits 6.5 s for its lane's E3) is answered `consumed` (`EnrollmentFailed` `consumed`) and restored; a third user after the cleanup reaches nothing (a lookup with the invitation's key fails: the key is off the list), no claim at the inviter, and ends `rejected` at its bootstrap expiry, restored; the inviter's lane list unchanged (one key), its only contact the first user, one group with it, none with the others; the first user using the invitation again gets the same id and sends no new request; its exact request replayed from its lane is counted a duplicate and changes no state (claim `established`). No E8, E2, E6. Report line `EN4 ` |
| EN5 | **AC-T-03** | `en5_replay_and_concurrent_claims` | `ask`, two users claim at the same instant: two pending requests; the confirmed one is `established`, the other `consumed`; a second confirmation is refused; exactly one contact. Auto-accept, two users at the same instant: exactly one `established`, the other `consumed`. At the enrollment Destination, each dropped and counted with no claim added and no `ENROLL_RESP` sent: a captured request replayed from another lane (`enroll_sender_mismatch`), one field changed under the old signature (`enroll_signature`), re-signed requests bound to another Destination (`enroll_wrong_binding`), naming another inviter (`enroll_wrong_inviter`), an unknown invitation id (`enroll_unknown_id`), for an outstanding invitation a request whose KeyPackage is another account's (`enroll_kp_invalid`, the engine's check) and a request from an existing contact (`enroll_already_contact`); a duplicate of a pending request makes one claim (`enroll_duplicate`); only retries of earlier answers leave the enrollment Destination meanwhile; at a requester whose request waits, a response signed by the inviter but bound to another request is dropped (`enroll_resp_wrong_request`) and its state (`requested` or `acknowledged`) does not change. No E8, E2, E6. Report line `EN5 ` |
| EN6 | AC-T-04 (simulated part) | `en6_interrupted_enrollment` | each of the six enrollment crash points (`EnrollAfterRequestPersisted` invitee, `EnrollAfterClaimPersisted`, `EnrollAfterAcceptPersisted`, `EnrollAfterResponseDelivered`, `EnrollAfterGroupCreated` inviter, `EnrollAfterResponseStored` invitee) is reached; after the restart at `EnrollAfterGroupCreated` the inviter finds the group by its owed Welcome at once (claim `welcomed`, not created again); after every restart both reach `established`, each side has exactly one contact and exactly one 1:1 group with the other, one message each way delivered once; the same after a restart (in-flight datagrams to the node lost) of the invitee after its request and after `accepted`, of the inviter with a pending `ask` request (accepted after the restart), with its group's Welcome in flight (`welcomed`), and while its response waits for its lane's E3 (publication delay 6.5 s); no E8, E2, E6 in any run. Report line `EN6 ` |
| EN7 | ADR-025 (all rows above) | `en7_transport_contract` | the simulated transport answers: E8 for a send to a remote without a credential (`UnknownRemote`), of 6 572 bytes (`TooLarge`), from an unknown id (`UnknownId`), A3 with 79 keys (`TooManyKeys`), with a key of small order and with the own LeaseSet key (`BadKey`), A1 with other keys for an open id (`OtherKeys`), a discovery role (`RoleNotSupported`) — in this order, the list unchanged; an A3 of an older version is ignored; E6 (nothing sent, the node told) for another Destination under the same b33 and for a LeaseSet key outside the remote's statics; a credential whose key is off the remote's list sends nothing and reports nothing; E2 before sending when the lane's allowlist lacks the remote's static (the node marks the peer refused; nothing reaches the network); the receiving lane's allowlist without the sender drops its datagram; after a start the node emits A1 and A3 for every local Destination, A4 for the lane and A5 for its contact before any A7, and the transport's state is the node's again; the message held by the receiver's F-4 arrives once the receiver's own state is back (its start); the enrollment Destination drops `PING`, `EVENT`, `ACK`, `KP_FETCH` from a contact's lane and from an unknown Destination (8 counted); with a publication delay of 6.5 s the accepted response leaves no earlier than 6.5 s after the A3 that holds the requester's key. Report line `EN7 ` |
| EN8 | — (ADR-023 items 1–3; D09 closes in WP3 patch 2) | `en8_lane_placement` | with a lane of one key: the inviter's second contact opens lane 2 (A1 `Lane { n: 2 }`), the card in its response names lane 2 and `lane_of` says so; messages each way in both lanes; a contact's frame arriving on the other lane is dropped (`dropped_wrong_lane`); the invitee whose lane 1 is full sends its next request from lane 2, whose card it names; no E8, E2, E6. Report line `EN8 ` |
| EN9 | — (spec §5.4 with the text rule, from B1) | `en9_profile_text_rule` | the own profile is cleaned before signing (an RLM in the name, tag characters and a second variation selector removed; the line feed of `about` kept) and arrives so; a received kind 0 whose name holds RLO is ignored (`profile_field_text`), the older valid profile kept; a pasted own kind 0 with LRM is cleaned and signed again (`profile_reissued`) with a `created_at` after the pasted one and verifies; an empty name counts as absent. Report line `EN9 ` |

Changed during the local runs, before any CI run ([p4-results.md](p4-results.md)
WP4 patch B1): EN3 and EN4 after finding 2 (a request after the cleanup
reaches nothing and ends `rejected`, not `consumed`); EN5 extended (a
KeyPackage of another account, an existing contact, a response bound to
another request); EN6's `welcomed` check (finding 6); EN7 sends after the
wrong static so that both E6 are exercised.

Also: every Phase 3 test keeps passing unchanged in its assertions (the
node's datagrams now leave as A7 of its lane 1; `take_actions` replaces
`take_datagrams`; `on_datagram` names the local Destination); migration
`0004` passes the storage tests (`fresh_database_reaches_latest` and the
others) and row P1's rules on table names.

Evidence: `crates/ci/core-evidence.sh` C1 lists the nine test names (C2
counts them); C8 requires the lines `EN1 ` … `EN9 ` in `p3-report.txt`.

**Met** in CI run 50348896434 (commit `5411041`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

**Amendment 2026-12-19** (owner decision, with patch C1; the run of record
above is unaffected): the inviter now rotates `kAB` as soon as the
enrollment is established (ADR-025 "Capacity of a lane": one client-list
version, no overlap of two keys), so for a short window its new lookups of
the invitee's lane fail by design. EN1 checks the published lists and the
absence of lookups with a key off a list at the moment both sides are
`established`; after that only the rotation's lookups are allowed (C1's
window). EN7 begins its interventions once that rotation is complete and
uses the rotated key where it used `kAB`. The texts of the rows are
unchanged; EN1's checks 120 s and 700 s later are made as before. C1's rows
RT1 … RT5 bound the window and cover an interrupted rotation.

**Amendment 2026-12-20** (owner decision of 2026-12-20, made with patch D1
before its first run; the run of record above is unaffected): a request
(one-time invitation or link) now leaves only after E3 of its lane's
client-list version that holds `kAB` (ADR-005 step 3 as amended, D1 note
1), as the accepted response already waited for the version that holds
the requester's key. EN7's last case uses the invitation once the
enrollment Destination's list is published and adds: **the request leaves
no earlier than 6.5 s after the requester's A3 that holds `kAB`**. The
other EN rows hold with the new behaviour as written. D1's rows RQ1 and
RF1 cover the rest of the two decisions.
Met in CI run 50733391188 (commit `ae99a3c`; EN7 PASS with its new clause).

### Patch B2 — public link, blocklist, revocation on the simulated network (job `core`)

Criteria fixed on 2026-12-19, before the first run. ADR-005 "Protocol —
public contact link" with its implementation notes (patch B2), spec §7.9 B
(revocation, the typed result of ADR-025), migration `0005`. Code:
`crates/inim-node` (`node/links.rs`, `node/revoke.rs`, `db/links.rs`, the
request rows shared with `node/enroll.rs`, `node/dests.rs`, `sim.rs`),
`crates/inim-core/migrations/0005_links.sql`. Test file
`crates/inim-node/tests/links.rs`; nodes of `SimNet::unpaired`, real
KeyPackages; LK2 also injects requests the test makes up (an npub with its
secret and a lane Destination no router knows: they pass every check on
arrival; their acknowledgements reach nobody). **No register row closes
here:** D08 and AC-T-30 close only on the stand (owner decision D10), and
the revocation rows (D05, AC-T-06, AC-T-07, AC-T-09) on the stand over WP3,
whose tests drive `Node::revoke_contact`.

| Row | Register | Test | Pass criterion |
|---|---|---|---|
| LK1 | AC-P4-D08, AC-T-30 (groundwork) | `lk1_public_link` | a link (no expiry, a name hint with an RLM) is created: URI `inim://i/`, at most 1 366 characters, the name cleaned before signing; a link Destination opened (A1 first) whose hash the invitation names and whose published list is exactly `lk_pub`; no 8-byte window of the owner's lane 1 hash, signing key or LeaseSet key in it; the preview says link, `ask`, no expiry, the owner's npub. Two users use it: both `acknowledged`, both queued (`waiting` 2, both listed with `link`), `LinkRequests` with 2 and no `EnrollRequest`; the requester's `until` = its request time + 14 days, its `kAB` on its lane's list; for 120 s no `ENROLL_RESP`, nothing from the owner's lanes, the requester's key ring only the link Destination; no contact. Accepted one by one: both `established`, the responses from the link Destination as Datagram2, each the other's contact, messages each way delivered once, SAS equal; the link `active`, its list unchanged; 120 s later each requester's allowlist and key ring hold only the owner's lane and the link Destination's key ring is empty. An existing contact's request at another link of the owner (re-signed by its key; its own node refuses with `already_contact`) is dropped (`enroll_already_contact`), not queued. No E8, E2, E6. Report line `LK1 ` |
| LK2 | AC-P4-D08 (groundwork) | `lk2_queue_limits` | with made-up requests: 20 per hour for 5 hours enter the queue, the 21st of each hour is dropped (`link_rate`, not stored); 100 pending; the 101st expires the oldest (first hour, lowest npub: deleted, its credential cleared with A6; `link_queue_evicted` 1; still 100); a newer request of a queued npub replaces it (`link_request_replaced`, the stored request is the new one), an older one is dropped (`link_stale_request`), the exact duplicate is acknowledged again (`enroll_duplicate`, one more A7 to it) without change; dropped and not stored, the queued count unchanged: an unknown link id (`enroll_unknown_id`), another binding (`enroll_wrong_binding`), another sender than the card's lane (`enroll_sender_mismatch`), a changed field under the old signature (`enroll_signature`), a request created more than 14 days ago (`link_stale`), a frame announcing 5 fragments (`enroll_too_many_fragments`); accepting a made-up request is refused (its KeyPackage fails the engine's check; `link_kp_invalid`), the request deleted, no contact, the owner's lane list empty; after 14 days every pending request expired (`link_request_expired` 99), the link Destination's key ring empty, its list still `lk_pub`, the link `active`, `LinkRequests` with 0. No E8, E2, E6. Report line `LK2 ` |
| LK3 | AC-P4-D08 (groundwork), §7.9 B | `lk3_reject_block_revoke` | a rejected request is deleted, no `ENROLL_RESP` for 120 s, the requester stays `acknowledged`, the link `active`; blocking a requester: on the blocklist, its request deleted and its credential cleared (A6 at the link Destination), its replayed request dropped (`enroll_blocked`), not stored; blocking a contact (publication delay 6.5 s): the owner's lane gets exactly A4, A6, A3 in this order; the typed result at once `applied`, `pending`, not `router_confirmed`, `sessions_closed` 1 (a message each way before); `router_confirmed` within 10 s; `RevocationChanged` `pending` → `applied` → `router_confirmed`; its static off the lane's allowlist, its lane out of the key ring, no longer a contact; its message no longer reaches the owner (its credential off the published list), the owner's send in their group is refused (`AccessRevoked`) and no A7 goes to it; the link serves another user to `established`, messages each way; unblock empties the blocklist, the blocked requester's request is queued again, the revoked contact stays revoked; a requester that blocks the owner ends its waiting request (`rejected`, `EnrollmentFailed` `blocked`), its lane's list, allowlist and key ring empty, and another link of the owner is refused to it (`blocked`); after the owner's restart the revocation is still `router_confirmed` and the lane's allowlist holds only the remaining contact; when the revoked contact has dropped the owner too, a new enrollment through its link makes each allowed again: a message each way in the new group. No E8, E2, E6. Report line `LK3 ` |
| LK4 | AC-P4-D08 (groundwork) | `lk4_revoke_and_expire_link` | revoking a link with two queued requests: exactly A2 for the link Destination, no session, `revoked`, `waiting` 2, its keys kept; revoked again → `link_ended`; a request after it reaches nothing (unresolved), no row; accepting a queued request opens it again (A1 first, the list `lk_pub`), a new request arriving meanwhile is dropped (`link_revoked`), the accepted one `established` with messages each way, the session closed after the answer, the keys kept for the other queued request; rejecting the last one deletes the keys; a link of 600 s ends by itself (`expired`, no session, `LinkExpired`), its URI refused 60 s later (`invitation_expired`), its queued request accepted and `established`, then its keys deleted; a fifth active link refused (`links_full`), one revoked (its keys deleted at once, its queue empty) makes room; the request that reached nothing ends `rejected` 14 days after it was made, its lane's list, allowlist and key ring empty. No E8, E2, E6. Report line `LK4 ` |
| LK5 | AC-P4-D08 (groundwork), §7.9 B.5 | `lk5_interrupted_link` | each crash point of a link enrollment (`LinkAfterRequestPersisted` at the arrival of the request; `EnrollAfterAcceptPersisted`, `EnrollAfterResponseDelivered` on the owner) is reached; after the restart the requester's retry is acknowledged (the request `pending`) or the enrollment resumes; each to `established`, one contact per side, one 1:1 group, messages each way; a revoked link with a queued request: no action for it at the restart, its keys kept, the acceptance after the restart opens it and the enrollment completes, then its keys are deleted; a restart while an accepted request of a revoked link waits for its lane's E3 (6.5 s): A1 for it at the start, `established`; a crash at `RevokeAfterPersisted` (blocking a contact): after the start A6 for its lane goes out again, the revocation reaches `router_confirmed`, the blocklist holds it, no contact, the lane's list, allowlist and key ring empty. No E8, E2, E6. Report line `LK5 ` |
| LK6 | ADR-025 (additions) | `lk6_contract_additions` | the simulated transport refuses A5 without a type-4 key (`NoX25519Key`) and with 17 keys (`TooManyKeys`), each E8 with action A5 and nothing stored, and takes 16; E2 for a send to a remote no router knows and the lane's allowlist does not hold, with no lookup; after a message each way, A4 without the peer's static answers E4 with `sessions_closed` 1 and a following A6 for it E9 with 0; A6 alone (after the node's state is back) 1, and 1 after a single send with nothing heard back; `revoke_contact` hands out A4 (the stored allowlist version), A6 (the contact's lane), A3 (the stored client-list version), in this order, E4 1, E9 0, `router_confirmed`, `sessions_closed` 1; called again it hands out nothing and stores no new revocation; a stranger refused (`not_a_contact`); with E9 withheld the revocation stays `pending` (not `applied`, not confirmed) past E3 and is `router_confirmed` once E9 arrives; an E8 for its A3 makes another revocation `failed` (not pending, not confirmed), and the E3 after it changes nothing. Report line `LK6 ` |

Also: every Phase 3 test and EN1 … EN9 keep passing; EN3's sub-check "a
link invitation refused with `link_not_supported` until patch B2" ends
with this patch as its text says: `en3` keeps the preview check (the link
told apart) and the use of a link is LK1's. Migration `0005` passes the
storage tests and row P1's rules on table names.

Evidence: `crates/ci/core-evidence.sh` C1 lists the six test names (C2
counts them); C8 requires the lines `LK1 ` … `LK6 ` in `p3-report.txt`.

**Met** in CI run 50486313452 (commit `5f7fe45`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

### Patch C1 — credential rotation on the simulated network (job `core`)

Criteria fixed on 2026-12-19, before the first run. ADR-005 step 10 and
spec §6.5 step 8, both as amended by ADR-025 "Capacity of a lane" (the
owner of the lane replaces the old key by the new one in one client-list
version, confirms after E3 for it, the holder then switches with A5), with
the implementation notes of ADR-005 (patch C1); migration `0006`. Code:
`crates/inim-node` (`node/rotation.rs`, `db/rotate.rs`, their hooks in
`node.rs`, `node/enroll.rs` and `node/dests.rs`; `sim.rs`: a refusal the test
injects, the log of lookups with a key off a list and of every E3),
`crates/inim-core/migrations/0006_rotation.sql`. Test file
`crates/inim-node/tests/rotation.rs`; nodes of `SimNet::unpaired`, real
KeyPackages. The **holder** is the inviter (one-time invitation or link),
the **owner** the invitee, whose lane `kAB` opens and whose private half
crossed the network in the request. **No register row closes here:** D04
and AC-T-05 close on the stand (owner decision D10; AC-T-05 with a full
lane of 78 keys and a send inside the window, ADR-025).

**The window** (amendment of EN1 and EN7 above, owner decision
2026-12-19). A lookup with a key off a list is allowed only to the holder,
from its lane, for the owner's lane, between the owner's E3 of the first
client-list version that holds the new key and the holder's first A5 with
the new key that the router took (no E8 for it). After that A5, to the end
of the test, there is none; nobody else makes one. The one exception: a
lookup of a restarted node's Destination before its first E3 after the
start (its list is not published again yet) is the restart's (row RT4). A
window closes within **2 s** in a run without loss, restart or E8, and
within **30 s** when the owner's datagrams to the holder are held until 2 s
after that E3, either side restarts during the rotation, or its A3 or A5
gets an E8. Measured locally before the first run: 0.25 s without; at most
10.6 s with (the holder restarted after the owner's E3, the owner's Applied
held).

| Row | Register | Test | Pass criterion |
|---|---|---|---|
| RT1 | D04, AC-T-05 (groundwork) | `rt1_rotation_after_enrollment` | after a one-time invitation and after a link the holder's rotation completes (the holder's row `done`, seq 1, no key kept; the owner's `confirmed`): in their 1:1 group the holder's `NewKey` (seq 1) carries the public half of its new credential and the owner's `Applied` follows; the private half is in no datagram; the owner's lane gets exactly one A3 for it, with as many keys as before (replaced, not added), and no published list ever holds both `kAB` and the new key; the holder emits exactly one A5 with the new key, after the owner's E3, and its router's key ring holds it; both bootstrap windows cleared; `CredentialRotated` once on each side; after the enrollment's own cleanup (120 s) `kAB` is on no client list (desired or published) and in no key ring of any router; `kBA` unchanged (its private half never left the invitee), no rotation the other way and the holder's list unchanged; every lookup off a list in the window, the window ≤ 2 s; past the one-time invitation's bootstrap window (expiry + 3 600 s) nothing more happens (no further A3 on the owner's lane, no `BootstrapExpired`, no `RotationOverdue`); a message each way delivered once after the rotation and again past the window. No E8, E2, E6. Report line `RT1 ` |
| RT2 | ADR-025 "Capacity of a lane" | `rt2_full_lane_and_window` | a lane of two keys (the node's lane size and the simulated router's bound both 2; the publication delay 6.5 s from Alice's enrollment on) full with Carol's rotated key and Alice's `kAB`: Alice's rotation is one A3 of 2 keys with no E8 (no `TooManyKeys`); no published list ever holds 3 keys or both of Alice's keys; with Bob's datagrams to Alice held from his A3 of the new key until 2 s after its E3, a message Alice sends then is looked up with `kAB` at least once, off the list, and is delivered after her A5, once; Bob's lane ends with exactly the two rotated keys; Carol's window ≤ 2 s, Alice's ≤ 30 s, every lookup off a list in one of the two windows; a message each way per pair delivered once. No E8, E2, E6. Report line `RT2 ` |
| RT3 | spec §6.5 step 8 (unrotated) | `rt3_unrotated_bootstrap_expires` | with the holder's datagrams to the owner dropped from the owner's `established` on (the `NewKey` never arrives): at the end of the bootstrap window (the invitation's expiry + 3 600 s, the same on both sides) the owner emits exactly one A3, within 2 s, whose published list lacks `kAB`, emits `BootstrapExpired` once, its row `expired` with seq 0 and its window cleared; the holder emits `RotationOverdue` once, 60 s later (`EXPIRY_SKEW_S`), its row `sent` and marked overdue, and keeps its credential `kAB` and its window; `kAB` is on no client list of any router; both stay contacts and the owner's allowlist still holds the holder's lane (no revocation); the owner's message reaches the holder; the holder's, with the drop lifted, reaches nothing in 10 min, every lookup off a list being the holder's for the owner's lane after the E3 that removed `kAB`; after a restart of each side neither event repeats and `kAB` stays off. No E8, E2, E6. Report line `RT3 ` |
| RT4 | AC-T-05 (groundwork) | `rt4_interrupted_rotation` | each rotation completes, with RT1's checks except the exact counts (holder `done`, owner `confirmed`, the public half sent, the private half in no datagram, never both keys published, the new key in the holder's key ring, after 120 s `kAB` on no list and in no key ring) and a message each way delivered once, after: a crash at `RotateAfterPersisted` (holder: its row stored with the new private key, which the row's `Debug` does not print; the `NewKey` goes out after the start, `rotation_resent` 1); a crash at `RotateAfterApplied` (owner: its inbox empty after the start, its first E3 after the start publishes exactly the new key); a restart of the holder and one of the owner while the owner waits for its E3 (publication delay 6.5 s); a restart of the holder after the owner's E3 with the owner's datagrams to it held; an E8 (`Control`) for the owner's A3 of the new key (exactly that E8; an A3 of the next version no earlier than 3 s later; `rotation_retry` 1, `rotation_a3_again` 1); an E8 for the holder's A5 with the new key (exactly that E8; the same A5 again no earlier than 3 s later; `rotation_retry` 1, `rotation_a5_again` 1); every window ≤ 30 s and every lookup off a list in the window or in a restart's gap. No E2, E6, and no E8 but the injected ones. Report line `RT4 ` |
| RT5 | ADR-005 step 10 (rules) | `rt5_rotation_rules` | after three rotations (Alice → Bob, Carol → Bob, Alice → Carol), each dropped and counted with no A3 on the owner, no A5 on the holder and no stored change: a `NewKey` in a group of three (`rotate_not_one_to_one`, at Bob and at Carol); in the 1:1 group a `NewKey` with another contact's key on that lane (`rotate_key_in_use`), with the owner's own LeaseSet key (`rotate_bad_key`), with an older or equal seq and another key (`rotate_stale`), a payload that does not decode (`rotate_invalid`), an `Applied` for a seq the holder never sent (`rotate_applied_unexpected`); the same `NewKey` again is counted a duplicate and answered with `Applied` again, which the holder counts a duplicate too (`rotate_duplicate` on both); a `NewKey` from a Phase 3 peer that is not a contact, in their group of two (`rotate_not_contact`, no A3); the rows stay (`confirmed`, seq 1); a message each way per pair delivered once. No E8, E2, E6. Report line `RT5 ` |

Also: every Phase 3 test, EN1 … EN9 (with the amendment above) and LK1 …
LK6 keep passing, the inviter now rotating after each of their
enrollments. Migration `0006` passes the storage tests and row P1's rules
on table names. Each of eight mutations of the node code makes a row fail
(local, before the first run; [p4-results.md](p4-results.md)).

On the stand the job `p4-stand` runs WP3's `stand_wp3` with a node that
rotates right after the enrollment: its TS rows meet the rotation window
(TS1, TS2). The run needs `P1-P7 ok` (`P1-P8 ok` if WP3 patch 1c is in
`main` first); a TS row that fails is analysed from `p4-wp3.txt` and
`p4-wp3-test.log` before the close-out (window or fault).

Evidence: `crates/ci/core-evidence.sh` C1 lists the five test names (C2
counts them); C8 requires the lines `RT1 ` … `RT5 ` in `p3-report.txt`.

**Met** in CI run 50519613258 (commit `71e8264`; results:
[p4-results.md](p4-results.md)), with the stand `P1-P8 ok`. No criterion
changed after its first run.

**Amendment 2026-12-20** (owner decision of 2026-12-20, made with patch D1
before its first run; the run of record above is unaffected): a refused A5
is matched by E8's `remote` whenever the E8 comes (ADR-025 as amended with
WP3 patch 2; ADR-005 D1 note 3); C1's 30-second rule (C1 note 5) is gone.
RT4 adds a case: **after a completed rotation, 40 s after the holder's last
A5 with the new key, that credential gone from the holder's router's key
ring (as after a reconnection) and an E8 for that A5 handed to the holder,
naming the owner's lane: the same A5 (that remote, the new key) exactly
once more, no earlier than 3 s after the E8; `rotation_retry` 1,
`rotation_a5_again` 1; the key in the key ring again; a message each way
delivered once; no E2, E6.**
Met in CI run 50733391188 (commit `ae99a3c`; RT4 PASS with the new case).

### Patch C2 — Destination migration and transport offers on the simulated network (job `core`)

Criteria fixed on 2026-12-20, before the first run. Spec §6.5 "Destination
migration" and §6.6 Tier A (the Phase 4 part: `transport.offer`, its
policy, the relay of an offer to its target), with the implementation notes
of ADR-005 (patch C2); migration `0007`. Code: `crates/inim-node`
(`node/card.rs`, `node/offer.rs`, `db/offer.rs`, their hooks in `node.rs`,
`node/dests.rs`, `node/enroll.rs`, `node/rotation.rs`, `node/revoke.rs`;
`sim.rs`: `card_hash`), `crates/inim-core/migrations/0007_offers.sql`. Test
files `crates/inim-node/tests/migration.rs` (CU) and
`crates/inim-node/tests/offers.rs` (OF); nodes of `SimNet::unpaired`, real
KeyPackages; a contact is made by a one-time invitation or a link, rotated
(C1) where the row says so. "Delivered once": the text is in the receiver's
store exactly once. **No register row closes here:** D06 closes on the
stand (owner decision D10); AC-T-10 with a lane migrated on the stand,
where the router admits the new Destination by its LeaseSet key (its
router part is WP3 patch 1b's TS3).

| Row | Register | Test | Pass criterion |
|---|---|---|---|
| CU1 | AC-T-10 (groundwork) | `cu1_lane_migration` | Alice enrolls Bob (one-time invitation) and Carol (link), both rotated; a message each way with Bob; `migrate_lane(1)` returns a new id: lane 1's session has a new Destination hash and the same LeaseSet key, the old session is closed; Alice's actions after the call begin with A2 of the old id, then A1 of the new id (role lane 1), then A3 and A4 of the new id and exactly two A5 on it (Bob's lane, Carol's lane); `LaneMigrated` (1, old, new) once; within 300 s Bob's and Carol's stored cards of Alice name the new Destination; the new Destination's published client list and allowlist equal the old one's; in each 1:1 group exactly one `card.update` from Alice, naming the new Destination; at Bob an A6 for Alice's old remote and an A5 for the new remote with the same credential, no A4; at Bob and at Carol at least one `EVENT` taken from the unknown Destination (`unknown_event` ≥ 1), `card_updated` 1, `CardUpdated` once, the old remote in no key ring; a message each way Alice–Bob and Alice–Carol delivered once, again after a restart of all three, and lane 1 keeps the new id. No E8, E2, E6. Report line `CU1 ` |
| CU2 | AC-T-10 (groundwork), spec §7.6 | `cu2_unknown_destination_intake` | after a message each way between Alice and Bob, at Bob's lane 1 from a Destination no contact is bound to: an ACK, a non-frame and a fragment of a group `EVENT` are dropped (`dropped_not_peer` + 3); that `EVENT` with its frame id changed is dropped (`id_mismatch` 1); the `EVENT` itself 30 times (`UNKNOWN_EVENTS_PER_MIN`) is taken each time (`unknown_event` + 30) and held unacknowledged each time (`unknown_event_held` + 30), the 31st that minute is dropped (`unknown_rate_limited` 1), Bob sends Alice no ACK in that second; a minute later it is taken again (`unknown_event` + 31, `unknown_rate_limited` still 1); `card_updated` 0; at Carol's lane 1, with no contact placed in it, the same `EVENT` is dropped before parsing (`dropped_not_peer` 1, `unknown_event` 0, `wire_cbor` 0; Phase 3 row B3's rule); a message each way Alice–Bob delivered once. No E8, E2, E6. Report line `CU2 ` |
| CU3 | ADR-005 `inim.card.update.v1` (rules) | `cu3_card_update_rules` | Alice's contacts Bob and Carol (policy `never`), Bob's contact Dave, a group of Alice, Bob and Carol; each payload below moves its counter at Bob and nothing else: in the 1:1 group of Alice and Bob — not a payload (`card_update_invalid`), a card of Carol's npub (`card_update_wrong_npub`), the card Bob holds (`card_update_not_newer`), a newer card naming Bob's own Destination (`card_update_own_dest`), naming Dave's (`card_update_dest_in_use`), naming Alice's held Destination and statics (`card_update_unchanged`), a card dated beyond `FUTURE_SKEW_S` (`card_update_invalid`); in the group of three a newer card of Alice's (`card_update_not_one_to_one`); Bob's `card_updated` stays 0, his stored card of Alice unchanged, no `CardUpdated`; a message each way Alice–Bob and Bob–Dave delivered once. No E8, E2, E6. A Phase 3 pair (`SimNet::new`) in their group of two: a `card.update` counted `card_update_not_contact`, `card_updated` 0. Report line `CU3 ` |
| CU4 | AC-T-10 (groundwork) | `cu4_migration_interrupted` | Bob (contact, not rotated) down; Alice crashes at `LaneAfterMigrated` (the call returns `Crashed`); after her start lane 1 has a new id with a new Destination and the same LeaseSet key, no action of hers names the old id after the start, `card_update_sent` 1; Bob started 120 s later takes the card (his stored card of Alice names the new Destination within 600 s); a message each way delivered once; after Bob's restart a message each way delivered once with `unknown_event` 0 at Bob. No E8, E2, E6. Report line `CU4 ` |
| CU5 | ADR-005 C2 note 1 | `cu5_busy_lane_and_two_migrations` | while Bob's enrollment by Alice's invitation is in flight `migrate_lane(1)` at Bob is refused `lane_busy` (`migrate_lane_busy` 1) with no action of Bob's; `migrate_lane(5)` is refused `no_such_lane`; after the enrollment and the rotation two migrations of Bob's lane 1 in a row (two different ids) end with Alice's stored card of Bob naming the newest Destination within 600 s and two `card.update`s in their 1:1 group; a message each way delivered once. No E8, E2, E6. Report line `CU5 ` |
| OF1 | D06 (groundwork) | `of1_offers_meet_through_a_relay` | policy `auto`; Alice enrolls Bob and Carol and founds a group with both; within 600 s Bob and Carol are peers of each other (a `peer_lane` row on each side), Alice having relayed their offers; a message from each of the three delivered once to the two others; each side holds the other's offered key on its list and its own credential for the other's lane (Bob's client key is the public half of Carol's credential and the reverse), no inviter and no bootstrap window; Bob's router's key ring for Carol's lane holds the public half of Bob's credential. Report line `OF1 ` |
| OF2 | D06 (groundwork), spec §6.6 policy | `of2_ask_never_refuse` | Bob and Carol `ask`, Dave `never`, a group of the four by Alice: Bob holds exactly Carol's offer and Carol exactly Bob's (`pending_offers`, with the group), Dave drops at least two offers (`offer_refused_policy`) and sends none; neither Bob nor Carol is the other's peer yet; Alice sees offers from Bob and from Carol to Dave; `accept_offer` for Dave at Bob is refused `no_such_offer`; Bob accepts Carol: Bob's side is complete at once, Carol's not; Carol accepts: they are peers within 300 s; a message from Alice, Bob and Carol delivered once to the two others; one `OfferRequest` and one `OfferCompleted` each at Bob and Carol. Dave turns `ask`: within 600 s Bob and Carol each hold exactly Dave's offer; Bob refuses (his offer to Dave deleted, nothing held), Carol accepts; Dave holds Carol's offer within 3 600 s, no earlier than 600 s after he turned `ask`, with `offer_resent` ≥ 1 at Dave and `offer_repeat_answered` ≥ 1 at Carol; Dave accepts: Carol and Dave are peers within 300 s; a message from Alice, Carol and Dave delivered once to the two others; within 7 200 s Bob counts Dave's resend (`offer_refused_before` ≥ 1), Bob and Dave are not peers, and Alice sees no offer from Bob to Dave after the refusal. No E8, E2, E6. Report line `OF2 ` |
| OF3 | D06 (groundwork) | `of3_lost_relay_and_resend` | policy `auto`; every copy Alice sends Carol of a frame Bob sent Alice is dropped for 9 min from the group's creation (at least one dropped); Bob and Carol become peers within 3 600 s, no earlier than 600 s after the group's creation, with `offer_resent` ≥ 1 at Carol and `offer_repeat_answered` ≥ 1 at Bob; a message from each of the three delivered once to the two others. No E8, E2, E6. Report line `OF3 ` |
| OF4 | D06 (groundwork) | `of4_crash_points` | policy `auto`; Carol crashes at `OfferAfterPersisted` and starts 2 s later: `offer_resent_after_start` 1; Bob crashes at `OfferAfterCompleted` and starts 2 s later: Carol is placed in a lane of his, on which his first actions after the start include A3, A4 and A5; they are peers within 3 600 s; a message from each of the three delivered once to the two others, again after a restart of all three; no offer row (`group_offer_out`, `group_offer_in`) left at Bob or Carol. No E8, E2, E6. Report line `OF4 ` |
| OF5 | ADR-005 `inim.transport.offer.v1` (rules) | `of5_offer_rules` | Bob `never`, Carol `ask`, a group of Alice, Bob and Carol; each offer to Carol below moves its counter at Carol: from Alice not a payload (`offer_invalid`), from Alice with Bob's card (`offer_wrong_npub`), from Bob with a card dated beyond `FUTURE_SKEW_S` (`offer_invalid`), with Carol's own LeaseSet key (`offer_bad_key`), with Alice's key on Carol's list (`offer_key_in_use`), with a card naming Carol's Destination (`offer_own_dest`), naming Alice's (`offer_dest_in_use`), from Alice with another key (`offer_known`); after Carol blocks Bob, his offer (`offer_blocked`); nothing held, Bob not Carol's peer; after the unblock a valid offer from Bob is held (Carol's `pending_offers` exactly Bob) and, accepted, makes Bob Carol's peer with the offered key as his client key. No E8, E2, E6. Report line `OF5 ` |
| OF6 | D06 (groundwork), ADR-023 | `of6_offer_lanes` | Bob with lane size one key and `lane_idle_s` 60, policy `auto`; Carol `never`; a group of Alice, Bob and Carol: Bob's offer to Carol is stored with lane 2 (up) and its card names lane 2's Destination; 300 s later lane 2 is still open and Bob is not Carol's peer; Carol turns `ask`: she holds Bob's offer within 3 600 s, accepts, they are peers within 600 s, Carol in Bob's lane 2; a message from each of the three delivered once to the two others; Carol migrates her lane 1 (retried every 10 s while `lane_busy`, at most 60 times): within 600 s Alice's and Bob's stored cards of Carol name her new Destination, Carol having sent an offer; a message from each of the three delivered once; Bob revokes Carol: lane 2 is closed (A2) within 600 s, and 1 800 s later Bob holds no offer to Carol. No E8, E2, E6. Report line `OF6 ` |

Evidence: `crates/ci/core-evidence.sh` C1 lists the eleven test names (C2
counts them); C8 requires the lines `CU1 ` … `CU5 ` and `OF1 ` … `OF6 ` in
`p3-report.txt`.

**Met** in CI run [50639384884](https://github.com/kidulinim/inim/actions/runs/50639384884) (commit `3975a69`: the first expert's
amendment of TS10, TS17, TS22 on top of C2): CU1 … CU5 and OF1 … OF6 PASS
in job `core` (C1–C9 ok, 245 tests), the stand PASS (P1–P9 ok). The
first run, on C2's own commit, [50551344883](https://github.com/kidulinim/inim/actions/runs/50551344883), met every C2 row as
well (`core` success, C1–C9 ok, 244 tests); its stand was invalid on WP3
row TS17 (a Destination the node closed by its own closing time before its
first E3; owner decision 2026-12-20, see WP3), and it was not rerun. No
criterion of C2 changed after its first run.

### Patch C2b — the end of an unanswered offer (job `core`)

Criteria fixed on 2026-12-20, before the first run of C2b (C2's rows above
are unchanged). ADR-005 "Implementation notes (patch C2)" note 8; migration
`0008`. Code: `crates/inim-node` (`node/offer.rs`, `db/offer.rs`, the event
in `node.rs`), `crates/inim-core/migrations/0008_offer_expiry.sql`. Test in
`crates/inim-node/tests/offers.rs`. No register row closes (D06 on the
stand, D10).

| Row | Register | Test | Pass criterion |
|---|---|---|---|
| OF7 | D06 (groundwork), ADR-023 | `of7_unanswered_offer_expires` | Bob (lane size one key, `lane_idle_s` 60) and Carol, both `ask`, in a group of Alice's, each hold the other's offer (`pending_offers` exactly the other) and answer none; Bob's offer is stored with lane 2; one hour before `OFFER_LIFETIME_S` after Bob's first offer, Bob's offer is still stored, lane 2 is open, and Bob has sent it again at least 10 times; 5 min after that time, at Bob and at Carol: no offer to the other stored, the other listed as expired (`offer_expired` 1, `OfferExpired` for the other exactly once), and Bob's lane 2 is closed (A2); no new offer from either is seen by Alice in the following day, which includes a restart of Bob; both still hold the other's offer; Carol accepts Bob's held offer: her side is complete at once with the key of Bob's expired offer and she is no longer listed as expired at Carol's; within 600 s Carol replaces Bob's key (`offer_key_replaced` ≥ 1): Bob holds a fresh offer to Carol, stored with a new lane 2 (a new id), Carol's row for Bob has that offer's key as client key and a card naming the new lane 2, and Bob no longer lists Carol as expired; Bob holds exactly Carol's offer, accepts it, and they are peers within 600 s, Carol in Bob's new lane 2; a message from each of the three delivered once to the two others. No E8, E2, E6. Report line `OF7 ` |

Evidence: `crates/ci/core-evidence.sh` C1 lists the test name (C2 counts
it); C8 requires the line `OF7 ` in `p3-report.txt`.

**Met** in CI run [50656747578](https://github.com/kidulinim/inim/actions/runs/50656747578) (commit `2774432`): OF7 PASS in job `core`
(C1–C9 ok, 246 tests), the stand PASS (P1–P9 ok, WP3 TS1 … TS22). No
criterion changed after its first run.

### An answer to a repeated offer has an end (job `core`)

Criteria fixed on 2026-12-30, before the first run. Found by the first expert:
240 answers each and 3 024 datagrams in two minutes between two members who had
both said yes. ADR-005 "Implementation notes (patch C2)" note 5. Test in
`crates/inim-node/tests/offers.rs`.

| Row | Register | Test | Pass criterion |
|---|---|---|---|
| OF8 | D06 (groundwork) | `of8_no_answer_to_an_answer` | Bob and Carol, both `ask`, in a group of Alice's; both offers expire; Carol accepts Bob's; Bob accepts hers right after his fresh offer went out again (`offer_resent`). In the 30 min after that each has answered a repeated offer at most once (`offer_repeat_answered`), in the day after none, and Alice has seen no further offer of either; the same with every datagram between Bob and Carol dropped for these 30 min, and there Carol has answered exactly once; a message from each of the three delivered once to the two others; Bob's offer sent once more right after them: `offer_repeat_known` at Carol, no answer; E8 none |

Evidence: `crates/ci/core-evidence.sh` C1 and C8 (`OF8 `).

### Patch D1 — a request after E3, refusals matched by their remote (job `core`)

Criteria fixed on 2026-12-21, before the first run. The two owner decisions
of 2026-12-20 for patch D: a request leaves only after E3 of its lane's list
with `kAB`; a refused A5 is matched by E8's `remote` (ADR-025, WP3 patch 2).
ADR-005 step 3 as amended and "Implementation notes (patch D1)". Code:
`crates/inim-node` (`node/enroll.rs`, `node/rotation.rs`, `node/dests.rs`,
`node/revoke.rs`, `node.rs`); no migration. Test file
`crates/inim-node/tests/refusals.rs`, with the amendments of EN7 (B1 above)
and RT4 (C1 above); nodes of `SimNet::unpaired`, real KeyPackages; an E8 is
injected by the simulated transport (reason `Control("injected")`) or
handed to the node (`on_transport_event`). "Delivered once": the text is in
the receiver's store exactly once. **No register row closes here** (D2,
on the stand).

| Row | Register | Test | Pass criterion |
|---|---|---|---|
| RQ1 | AC-P4-D02, AC-T-04 (groundwork; ADR-005 step 3) | `rq1_request_after_e3` | with a publication delay of 6.5 s and the inviter's enrollment (or link) Destination's list published before the invitation is used: (a) a one-time invitation: the requester's first `ENROLL_REQ` datagram leaves no earlier than the publication (E3) of the first version of its lane that holds `kAB`, itself no earlier than 6.5 s after that A3; `enroll_request_sent` 1; no lookup with a key off a list; (b) the same through a link, accepted by its owner; (c) the requester restarted 1 s after using the invitation, before that E3 (no request sent yet): its first request after the start leaves no earlier than the first publication of its lane after the start, itself no earlier than 6.5 s after the start; `enroll_request_sent` 1; (d) the same restart with the start's A3 of that lane refused: exactly that E8, an A3 of the next version no earlier than 3 s later, the request no earlier than that version's publication, `enroll_retry` 1, `enroll_a3_again` 1; (e) an E8 for the requester's first A3 that holds `kAB` (no restart): exactly that E8, an A3 of the next version no earlier than 3 s later, the request no earlier than its publication, `enroll_retry` 1, `enroll_a3_again` 1; (f) an E8 for the inviter's accepting A3 that holds `kBA`: exactly that E8, an A3 of the next version no earlier than 3 s later, `ENROLL_RESP` no earlier than its publication, `enroll_retry` 1, `enroll_a3_again` 1. In each case both reach `established` and a message each way is delivered once; no E2, E6, and no E8 but the injected one. Report line `RQ1 ` |
| RF1 | AC-T-05 (groundwork; ADR-025 E8 `remote`) | `rf1_refusals_matched_by_remote` | (a) Bob enrolled by Alice (rotated); Bob restarts and his first A5 for Alice's lane is refused, the E8 naming that remote: exactly one E8 for an A5; the same A5 (remote Alice's lane, the public half of Bob's current credential, which never rotated) again no earlier than 3 s later; `a5_retry` 1, `a5_again` 1; Bob's router's key ring holds Alice's lane; any other E8 is an A7 of Bob's refused `UnknownRemote` before that A5 came again; a message each way delivered once; (b) an E8 handed to Alice for an A5 on her lane naming a remote she holds no credential for there: `refused_a5_unmatched` 1, no A5 of Alice's within 60 s; (c) Alice revokes Bob and Carol, both in one lane of hers, in one call, every A6 of hers for Bob's lane refused: Carol's revocation reaches `router_confirmed`, Bob's is `failed`, every E8 is for an A6 of Alice's; (d) the requester's first A5 for the inviter's enrollment Destination refused: exactly one E8 for an A5, the same A5 (Destination, remote, key) again no earlier than 3 s later, `a5_retry` 1, `a5_again` 1 at the requester, both `established`, a message each way delivered once, any other E8 an A7 of the requester's refused `UnknownRemote` before that A5 came again; (e) the same for the inviter's first A5 at its enrollment Destination (for the requester's lane), counted at the inviter. No E2, E6, and no E8 but the injected ones and the A7s named. Report line `RF1 ` |

Also: every Phase 3 test, EN1 … EN9 (EN7 with its amendment), LK1 … LK6,
RT1 … RT5 (RT4 with its amendment), CU1 … CU5, OF1 … OF7 and LN1 … LN4 keep
passing with the request waiting for E3 and the A5 matched by its remote.
Each of eight mutations of the node code makes a row fail (local, before
the first run; [p4-results.md](p4-results.md)).

Evidence: `crates/ci/core-evidence.sh` C1 lists `rq1_request_after_e3` and
`rf1_refusals_matched_by_remote` (C2 counts them); C8 requires the lines
`RQ1 ` and `RF1 ` in `p3-report.txt`. The stand is unchanged (P1 … P11 as
before, `wp4 skipped: no stand_wp4.rs` until D2).

**Met** in CI run [50733391188](https://github.com/kidulinim/inim/actions/runs/50733391188) (commit `ae99a3c`): RQ1 and RF1 PASS in job
`core` (C1–C9 ok, 254 tests), with EN7 and RT4 as amended, and the stand
PASS (P1–P11 ok, WP3 TS1 … TS22, `wp4: no stand_wp4.rs`). No criterion
changed after its first run.

### Patch D2's stand: how it runs and what proves it (first expert, 2026-12-21)

Patch D is two patches: D1, the node on the simulated network; D2, the
second expert's rows on the fork stand, in `crates/inim-transport/tests/stand_wp4.rs`
(its only file in the crate; it uses `stand_support`, above). The rows and
their criteria are D2's, written before its first run. Fixed here:

- `crates/ci/p4-stand.sh` runs `stand_wp4` after WP3, on a fresh stand of
  its own started as WP3's (two attempts): `cargo test -p inim-transport
  --test stand_wp4 --locked -- --ignored --test-threads=1`; files
  `p4-wp4-test.log`, `p4-wp4.txt` (the rows, `WP4 SDk PASS|FAIL …`),
  `wp4-stand-start.log`, `wp4-stand-ctl.log`, and `wp4-routers.tar.gz`
  when it failed; `p4-run.txt` `wp4_stand_started attempts=N`, `wp4 rc=N`.
  Until the file is in the tree: `wp4 skipped: no stand_wp4.rs`.
- `p4-evidence.sh` **P11**: when `stand_wp4.rs` is in the tree, its one
  line `//! rows: SD1 SD2 … SDn` lists the rows; `p4-wp4.txt` holds exactly
  those rows in that order, each PASS; `p4-wp4-test.log` `test stand_wp4
  ... ok`, `1 passed`, no FAILED; `wp4_stand_started attempts=1|2`, `wp4
  rc=0`. Without the file: `wp4 skipped: no stand_wp4.rs` and no
  `p4-wp4.txt`. `result.txt` shows `wp4: rows from …` or `wp4: no
  stand_wp4.rs`; validation `P1-P11 ok`.
- The job `p4-stand` may take 180 min (was 120).

In place since CI run 50677619074 (`f280e31`): `wp4 skipped: no
stand_wp4.rs`, `result.txt` `wp4: no stand_wp4.rs`, `P1-P11 ok`. P11's
other branch (rows from the file) runs first with D2.

### Patch D2 — WP4's rows on the fork stand (job `p4-stand`)

Criteria fixed on 2026-12-21, before the first run. The stand evidence of
the rows that close only on the stand (owner decision D10 of 2026-12-18):
AC-P4-D03, D04, D06, D08, AC-T-04, AC-T-05, AC-T-10 and AC-T-30. Test
`stand_wp4` in `crates/inim-transport/tests/stand_wp4.rs` on the shared stand
code (`stand_support`), run as fixed above; no change to the node, the
transport or the CI scripts. Profiles, each an `inim-node` with
`inim-transport`: Alice and Erin on `srv`; Bob, Carol, Dave, Frank and Henry
on `cli`. **A lookup "with a key"** is made by a fresh Destination of the
test on the other router (unpublished, one tunnel each way), holding that
key in its key ring for the lane looked up, as WP3's TS14: "not resolved"
means two lookups, each answered (`HostReply` not 0); "resolved" means
`HostReply` 0 within three. **Made-up requesters** (SD8 … SD10) are
Destinations of the test on `cli`, each with a signed card naming its own
hash and a request whose KeyPackage is never checked (only acceptance checks
it, and none is accepted); a request is sent at most three times, 20 s
apart, until it shows at Alice. "Delivered once": the text is in the
receiver's store exactly once. Times in brackets are each step's limit.

| Row | Register | Pass criterion |
|---|---|---|
| SD1 | AC-P4-D03 | a one-time invitation of Alice under `ask`, handed over after E3 of the enrollment Destination's list holding it (180 s); before use, its key `ik` resolves the enrollment Destination. Bob uses it: his first A7 to the enrollment Destination comes no earlier than E3 of his lane's list version holding `kAB` (WP4 D1); Alice lists his request (not a link's) and Bob is `acknowledged` (300 s); 60 s later Bob is still `acknowledged`; after `accept_request` both `established` with their 1:1 group on both sides (420 s); a message each way delivered once (300 s); the invitation `consumed`; Alice hands an A3 of the enrollment Destination without `ik_pub` (300 s) and gets its E3 (180 s); then `ik` no longer resolves it |
| SD2 | AC-T-04 | a one-time invitation of Alice under `ask` to Carol; with her request pending (claim `pending`, Carol `acknowledged`; 300 s) Alice's core is stopped and started after 2 s: E5 up for her lane 1 and the enrollment Destination (240 s), the claim still `pending` and listed; Alice accepts and her core is stopped at once (the claim `accepted`, no A7 to Carol's lane handed since the acceptance) and started after 2 s: E5 up for lane 1 (240 s); both `established` with the group (420 s); exactly one contact row on each side for the other and exactly one 1:1 group on each side; a message each way delivered once (420 s) |
| SD3 | AC-P4-D08, AC-T-30 | no profile has a link (`links()` empty, no A1 with a link's role); Alice creates a link (no expiry), E3 for its list (180 s); Dave and Frank use it: both listed as link requests and `acknowledged` (300 s), `waiting` 2; 60 s later both still `acknowledged`; until then neither has handed an A5 or A7 naming any Destination but the link's, nor holds a contact row for Alice (no lane address before acceptance). Dave accepted: `established` with the group (420 s), his stored card of Alice names her lane 1, a message each way delivered once (300 s). Frank rejected: his request gone (no claim, not listed), exactly one A6 at the link Destination for his lane; 60 s later he is still `acknowledged`; Alice's lane 1: its client list grew by Dave's key alone, its allowlist kept every key and holds no static of Frank's; the link `active` |
| SD4 | AC-P4-D04 | for Bob (SD1, one-time) and Dave (SD3, link): Alice's rotation `done` and the owner's `confirmed` (300 s); among the owner's A3s of its lane one step goes from a list holding `kAB_pub` to one of the same size holding the new key and not `kAB_pub`, and no list holds both; Alice's stored card of the owner names its lane 1; with `kAB` (from the owner's stored request) a lookup of that lane from `srv` does not resolve, with the new key (Alice's credential) it resolves; a message each way delivered once (300 s) |
| SD5 | AC-T-05, ADR-025 "Capacity of a lane" | Erin's node, before her transport starts, uses 77 one-time invitations of made-up inviters (valid and signed; their enrollment Destinations exist nowhere, so her requests never resolve): her lane 1 holds 77 keys; after her start E5 up for lane 1 (240 s). Bob's one-time invitation (auto-accept): Erin's first A3 of lane 1 holding `kAB_pub` has exactly 78 keys and gets E3; she hands an A3 of lane 1 with 78 keys without `kAB_pub` (600 s) and gets its E3 (180 s); both `established`; Bob's switch, an A5 for Erin's lane after that A3, within 300 s, his rotation `done`; a message Bob sent when that A3 was handed (after it, before his switch) is delivered to Erin exactly once; every A3 of Erin's lane 1 holds at most 78 keys; no E8 at Erin; then with `kAB` a lookup of her lane from `cli` does not resolve, with the new key it resolves; a message each way delivered once (300 s) |
| SD6 | AC-T-10 | Carol's lane 1 holds Alice (Alice's stored card of Carol names it); `migrate_lane(1)` (again every 10 s while `lane_busy`, at most 60 times) returns a new id: Carol hands A2 of the old id, the new Destination has the old LeaseSet key; Alice's stored card of Carol names the new Destination (600 s); a message each way delivered once (420 s); at Alice at least one datagram from the new Destination and none from the old one from 5 s after the call; Alice's allowlist of her lane (node) and her router's `allowlist.keys` unchanged; at Alice `card_updated` +1 and `unknown_event` at least +1 (the migration path: an MLS `EVENT` from an unknown Destination) |
| SD7 | AC-P4-D06 | Bob and Carol `ask`, Dave `never`; Alice founds a group with the three (`GroupCreated`, 300 s); Bob holds exactly Carol's offer, Carol exactly Bob's, Dave dropped at least two (`offer_refused_policy`) (900 s) and has sent none. With Bob's credential for Carol's lane (his offer) a lookup of her lane from `srv` does not resolve; Bob accepts: his side alone complete (his contact row for Carol, none at Carol), E3 for his lane's list (180 s); then Carol's credential resolves Bob's lane and Bob's still does not resolve Carol's; Carol accepts: contact rows on both sides (300 s), E3 for her lane's list (180 s), and Bob's credential resolves her lane; a message from Bob and one from Carol in the group, each delivered once to the other (420 s) and each carried straight from the sender's lane (at least one datagram from it at the receiver); Dave holds no offer and no contact row for Bob or Carol, and none of the keys they offered him is on a list of his |
| SD8 | AC-P4-D08, AC-T-30 | a second link (E3 180 s); 23 made-up requesters with tunnels (120 s). X's request queued at link 1; Alice blocks X: its request gone, exactly one A6 at link 1 for X's Destination; X's request to link 2 dropped by the node (`enroll_blocked` +1); after a new request of X's to link 1 nothing of X is stored or listed (dropped by the node, or already by the router, whose sessions with X the A6 closed). Alice blocks Bob, a contact: her actions for his lane begin A4, A6, A3, the A6 for Bob's lane; `router_confirmed` (180 s); X and Bob on the blocklist; with Bob's credential a lookup of Alice's lane from `cli` does not resolve. Henry uses link 1: queued (300 s), accepted, `established` with the group (420 s), a message each way delivered once (300 s) |
| SD9 | AC-P4-D08, AC-T-30 ("limits hold") | at link 2, made-up requesters 1 … 20 each queued, `waiting` 20; the 21st dropped (`link_rate` +1, no claim), `waiting` 20; at link 1, requester R queued, its newer request replaces it (`link_request_replaced` +1, the stored request is the newer), the same request again is a duplicate (`enroll_duplicate` +1); link 1's `waiting` one more than before. (The queue's cap of 100 needs five hours at 20 an hour: LK2 on the simulated network.) |
| SD10 | AC-P4-D08, AC-T-30 | Alice revokes link 1: exactly A2 for its Destination, the link `revoked`; then the 21st requester of SD9 sends a request to it: no claim, no datagram from that requester at Alice, `link_revoked` unchanged, whether its LeaseSet still resolves or not |
| SD11 | ADR-025 (the contract) | over the whole run no E8, no E2, no E6, and every Destination reported up got E3 (`Contract::clean`) |

Evidence: P11 (above) with `//! rows: SD1 SD2 SD3 SD4 SD5 SD6 SD7 SD8 SD9
SD10 SD11`; the rows' details in `p4-wp4.txt`. A failed row fails the run
of record; the rows are never rerun one by one.

**Met** in CI run [50760431926](https://github.com/kidulinim/inim/actions/runs/50760431926) (commit `f8b1579`): SD1 … SD11 PASS
in job `p4-stand` (P1–P11 ok, `wp4: rows from
crates/inim-transport/tests/stand_wp4.rs`, the stand at the first attempt),
with `core` C1–C9 ok (254 tests; `stand_wp4` ignored there). No criterion
changed after its first run.

### Patch D3 — `HELLO` when a lane opens, a revoked one-time invitation, a migration offers and link requests do not hold (job `core`)

Criteria fixed on 2026-12-21, before the first run. The node on the
simulated network through ADR-025's actions and events (ADR-005
"Implementation notes (patch D3)"); no register row closes (they closed with
D2). Three additions to the simulated network (feature `sim`), off unless a
test turns them on: **`bounce(name)`**, the node's router restarts — every
session of the node goes down (E5 down), loses its ECIES sessions and comes
up again (E5 up, then E3 of its list) while the node keeps running; and
**`stale_sessions`**, a router keeps using the ECIES session it holds with a
remote's static key after the remote's session restarted, so nothing it
sends there is read, whatever the remote sends it, until that session is
closed by A4 or A6 (i2pd replaces such a session only when it is older than
120 s, `ECIESX25519_RESTART_TIMEOUT`; this is the worse case);
`stale_dropped` counts those datagrams; and **`ns_limit`**, a session takes
a New Session — a datagram from a sender that has heard nothing from it
since its session with that sender started or was closed by A4 or A6 — only
when more than 200 ms passed since the last New Session it took, from any
sender, and drops it otherwise (i2pd's `INCOMING_SESSIONS_MINIMAL_INTERVAL`,
"Incoming sessions come too often"; found on the first expert's stand with
the preliminary D3); `ns_dropped` counts those datagrams. The simulated
network also records each datagram handed to a node (`delivered`: when a
node first heard from another). "Delivered once": the text is in the
receiver's store exactly once. "Cold gaps from t": the times between one
node's datagrams to another sent from t on and before the first datagram of
the other's handed to it after t. Owner decision of 2026-12-21: `HELLO`
tells the contacts of a lane when it opened (a start, an unlock, a restart
of the router), more precisely than its new LeaseSet already does —
accepted.

| Row | Test | Pass criterion |
|---|---|---|
| HL1 | `hl1_hello_after_a_start` | with `ns_limit`. Alice with a lane size of two keys enrolls Bob and Carol (her lane 1), Dave and Erin (lane 2), and revokes Erin. (a) Alice's node restarts: for each of her lanes, after the lane's first E3, exactly one `HELLO` frame (one frame id; attempts of it again allowed) from that lane to each contact placed in it — Bob and Carol from lane 1, Dave from lane 2 — and none to Erin; none before its lane's E3; the first attempts of Alice's `HELLO`s at least 250 ms apart; each body: versions `[1]`, no features, max frame 6 571. (b) More than 60 s later Alice's router restarts (`bounce`): again exactly one `HELLO` frame to each of Bob, Carol and Dave, after the next E3 of its lane. (c) No `HELLO` after an E3 that follows neither a start nor an E5 down (Erin's revocation's) or that a lane opened for a placement gets (lane 2 when Dave was placed). After (b) Bob, Carol and Dave each count `hello_reset` 2. (d) More than 60 s later, with each E3 5 s after its session is up (`publish_delay_ms`), Alice's router restarts again and Carol sends Alice a text 1.5 s later: a datagram of Carol's is handed to Alice before the next E3 of lane 1; Alice then sends `HELLO`s to Bob and Dave and none to Carol (`hello_not_needed` 1); Carol's text delivered once; Carol's `hello_reset` still 2. No E8, E2, E6. Report line `HL1 `. **Changed 2026-12-27 (Phase 5 patch 5; ADR-005 D3 note 1):** the `HELLO`s of (a) and (b) leave when the lane opens, none before that. (d) The E3s come 8 s after the lanes are up and the network drops what Bob sends until then: one `HELLO` each to Bob, Carol and Dave within 1 s of the opening, a second, new one within 1 s of the E3 to Bob alone (`hello_not_needed` 2) |
| HL2 | `hl2_reset_on_hello` | Alice enrolls Bob, Carol and Dave; a message each way with each. (a) Bob's node stops; Alice sends Bob a text; a datagram from Bob's lane reaches Alice 1 s before Bob's node starts (Bob no longer silent: no retry is made due by it); on Bob's `HELLO` Alice hands, for her lane, A6 for Bob's lane, then A5 for Bob's lane with the credential she held for it (the public half of her A5 before), and no A7 to Bob's lane before that A5; her first datagram to Bob after the A6 is an `ACK` naming his `HELLO`'s frame id RECEIVED, less than 250 ms after the A6; her text goes out again exactly 250 ms after that `ACK`, before that frame's retry was due (its previous attempt less than 2.4 s, the shortest retry delay, before); her cold gaps to Bob from the A6 all at least 250 ms; the text is delivered once; her E9 for Bob's lane goes to no revocation (`hello_reset_cleared` 1). (b) A `HELLO` with a new frame id from Bob's lane 2 s after the reset: no A5 or A6 of Alice's for Bob's lane, `hello_limited` 1, and up to 6 s after the reset no `ACK` naming it; the same frame again 6 s after the reset: A6 and A5 again (`hello_reset` 2); the same frame once more 7 s after the reset: no A5 or A6, `hello_repeat` 1; within 1 s after it Alice's `ACK`s to Bob name that frame RECEIVED exactly twice. (c) A `HELLO` from a Destination that is no contact of Alice's: no action, `hello_reset` unchanged. (d) Alice takes a `HELLO` from Carol and revokes Carol before the transport answers: the reset's E9 is not the revocation's (`hello_reset_cleared` +1); the revocation ends `router_confirmed` and `applied`, its `sessions_closed` equal to its own E4's and E9's; Carol's lane in no key ring of Alice's. (e) The same with Dave and the reset's A6 refused (E8 A6 naming Dave's lane): the refusal fails no revocation (`hello_reset_refused` 1), Dave's revocation ends `router_confirmed`. No E2, E6; no E8 but (e)'s. Report line `HL2 ` |
| HL3 | `hl3_hello_brings_the_text` | with `stale_sessions` and `ns_limit`. (a) Alice and Bob, a message each way; Bob's node stops; Alice sends Bob a text; 30 s later Bob's node starts: the text is delivered once within 60 s of the first E3 of Bob's lane; a text from Bob delivered once to Alice. (b) The same with Bob's router restarted (`bounce`; Bob's node runs on): a text Alice sent during the restart delivered once within 60 s of the next E3 of Bob's lane. (c) Control: as (a) with every `HELLO` of Bob's dropped by the network: 300 s after the first E3 of Bob's lane Alice's text is not in Bob's store, and `stale_dropped` > 0. No E8, E2, E6. Report line `HL3 ` |
| HL4 | `hl4_hello_paced_and_retried` | with `stale_sessions` and `ns_limit`; Alice and Bob enrolled, a message each way. (a) Bob's node stops; Alice sends Bob a text; 30 s later Bob's node starts and Bob sends Alice a text at once: Bob's first `HELLO` leaves within 250 ms of the first E3 of his lane, with at least one `EVENT` of his to Alice after it; Bob's cold gaps to Alice from his start and Alice's cold gaps to Bob from her A6 for Bob's lane all at least 250 ms; both texts delivered once; `ns_dropped` 0; Alice `hello_reset` 1; Bob `hello_answered` 1 (Alice's `ACK` of his `HELLO` took it off his queue), `hello_retry` 0. (b) As (a) without Bob's text, the network dropping Bob's first `HELLO` datagram: Bob sends exactly two `HELLO` datagrams, one frame id, the second 2 400 … 3 850 ms after the first (3 s ± 20 %, plus one gap); Alice `hello` 1, `hello_reset` 1; Bob `hello_retry` 1, `hello_answered` 1; Alice's text delivered once. (c) As (b) with every `HELLO` of Bob's dropped: within 240 s of his start exactly five `HELLO` datagrams, one frame id, the k-th after the one before between 0.8 and 1.2 times 3 s × 2^(k−2) (plus one gap); Bob `hello_given_up` 1, `hello_retry` 4; Alice `hello` 0; Alice's text not in Bob's store. (d) As (b), the network dropping every `ACK` of Alice's to Bob instead: Alice's text delivered once; Bob sends exactly one `HELLO` datagram, `hello_heard` 1 (he heard Alice before its retry), `hello_retry` 0; Alice `hello_reset` 1. (e) Bob's router restarts (`bounce`; his node runs on, warm towards Alice before) and Bob sends Alice three texts at once: each delivered once within 60 s of the next E3 of his lane; from that E3 until a datagram of Alice's is handed to Bob, his only datagram to her is the `HELLO` (the rule for a silent peer, B6, holds the texts behind it); `ns_dropped` 0; Alice `hello_reset` 1. No E8, E2, E6. Report line `HL4 `. **Changed 2026-12-27 (Phase 5 patch 5):** "the first E3 of his lane" in (a) and (b) is "the opening of his lane". (e) Nothing leaves before Bob's lane is open; then his `HELLO` goes first and the texts behind it, at least 250 ms apart until he heard Alice |
| IR1 | `ir1_revoke_invitation` | Alice's invitation I1 (`ask`) used by Bob, his request listed; `revoke_invitation(I1)` returns `Ok`: `invitation_state` `revoked`; Alice hands an A3 of the enrollment Destination whose list holds no key of I1 and gets its E3; Bob's request is no longer listed and is answered: Bob's state `expired` within 120 s; no `InvitationExpired` for I1; I1 again: refused `not_outstanding`; an unknown id: refused `unknown_invitation`. I2 (`auto_accept`) used by Carol, accepted, `consumed`: refused `not_outstanding`; Alice and Carol `established`. I3 revoked unused; then Dave uses it: his sends to the enrollment Destination find its list without I3's key (lookups off the list), no request of Dave's at Alice. After Alice's restart I1 and I3 are still `revoked`; with no invitation outstanding, the enrollment Destination closes (A2) within 1 800 s of the restart (`ENROLL_CLOSE_S` after its last request settled: Bob's answer, given up after its attempts). No E8, E2, E6. Report line `IR1 ` |
| MG1 | `mg1_migration_offers_and_link_requests` | Carol's lane 1 holds Bob, her contact, and, unanswered: her offer to Frank in a group of Alice, Carol and Frank (Frank `ask`, holding it) and her request to Erin's link (queued, Carol `acknowledged`). `migrate_lane(1)` at Carol succeeds at the first call. Within 60 s Carol's offer to Frank goes out again and Frank's held offer of Carol's names her new Destination. Her request leaves again from the new Destination only after E3 of its list holding the request's `kAB` (D1): at Erin `link_request_replaced` 1, the stored request's card names the new Destination, Erin's link Destination gets A6 for Carol's old lane and A5 for the new one. Frank accepts: Carol and Frank peers, Frank's stored card of Carol names the new Destination; Erin accepts: Carol and Erin `established`; a message each way Carol–Frank (in the group) and Carol–Erin delivered once; Bob's stored card of Carol names the new Destination (CU1's path). A one-time request in flight still holds a lane (CU5, unchanged). No E8, E2, E6. Report line `MG1 ` |
| MG2 | `mg2_accepted_link_request_replaced` | Carol's request to Erin's link queued; Erin accepts it while the network drops every `ENROLL_RESP` of Erin's to Carol; Carol, still `acknowledged`, migrates her lane 1: her new request reaches Erin, who rolls the accepted one back (`EnrollmentFailed` with reason `request_replaced`, no contact row for Carol, A6 for Carol's old lane at her lane and at the link Destination) and queues the new one (listed, pending); Erin accepts again: Carol and Erin `established`, Erin's stored card of Carol names the new Destination, a message each way delivered once. No E2, E6. Report line `MG2 ` |

Evidence: `crates/ci/core-evidence.sh` C1 lists the seven tests and C8 the
lines `HL1 `, `HL2 `, `HL3 `, `HL4 `, `IR1 `, `MG1 `, `MG2 ` in
`p3-report.txt`. The
stand is unchanged (P1 … P12; WP4's SD1 … SD11 and WP3's TS1 … TS22 run
with D3's node and must still pass).

**Met** in CI run [51124962007](https://github.com/kidulinim/inim/actions/runs/51124962007)
(commit `7c5512d`, one run of record with 5b and 5c): HL1 … HL4, IR1, MG1
and MG2 PASS in job `core` (C1–C9 ok, 277 tests); in job `p4-stand` (P1–P13
ok, every stand at its first attempt) SD1 … SD11 and TS1 … TS22 PASS with
D3's node. No criterion of D3 changed after its first CI run.

### Patch D4 — two people ask each other at once; a request given up; a revoked contact the router lets through (job `core`)

Criteria fixed on 2026-12-22, before the first run. The node on the
simulated network (ADR-005 "Implementation notes (patch D4)"); no register
row closes. "Both accepted": each side accepted the other's request before
either answer was taken; counted by `enroll_crossed_yielded` (an acceptance
rolled back). "One contact each way": each is an active contact of the other
in a lane, both hold exactly one 1:1 group and it is the same one, their SAS
is the same, and neither has an open request to, or a waiting request of,
the other. A "text each way": one chat text from each delivered to the
other. No E8 and no E6 in any row.

| Row | Test | Pass criterion |
|---|---|---|
| CR1 | `cr1_both_ask_at_once` | Alice and Bob each hold a one-time invitation (`auto_accept`) of the other's and use it, the second 0, 50, 200 ms, 1 s and 10 s after the first, either first (10 runs): within 300 s one contact each way, no `EnrollmentFailed` at either, a text each way. Both accepted in at least 2 runs; in each of these the contact row at both names the smaller npub as inviter, and the invitation of the larger reads `consumed` |
| CR2 | `cr2_asked_while_away` | Each uses the other's invitation while the other's node is down (10 min each); then both nodes come up together, or the second while the first runs; either away first (4 runs): within 900 s one contact each way, a text each way |
| CR3 | `cr3_asking_is_consent` | The invitations ask their owner (`ask`). Y uses X's; 0, 20 s or 2 h later X uses Y's (6 runs; when later, Y's request is listed at X until then): within 300 s one contact each way without a decision of either, no request listed at either, a late `accept_request` refused, a text each way; Carol's request to another `ask` invitation of X, whom X never asked for, is listed 300 s later. And with Y's invitation revoked before X uses it (2 runs): Y's request at X makes the contact and one group within 300 s, a text each way |
| CR4 | `cr4_one_invitation_revoked` | Y uses X's invitation while X's node is down; X comes up, revokes it, and uses Y's; X's enrollment Destination open (another invitation) or closed, both orders (4 runs): within 300 s one group, the same at both, nothing open at X, Y's request `established` or `expired`; a text each way |
| CR5 | `cr5_crashes` | Both ask at once (`ask` invitations), and one node crashes at one of eight points: after its request, a claim, an acceptance, the rollback of its acceptance, the stored answer, the answer's `ACK`, the created group, the established enrollment (16 runs, either node): started again 5 s later, within 900 s one contact each way, a text each way; the rollback point is reached at exactly one node. And X, who asked through an invitation Y had revoked, crashes with Y's request stored and not yet accepted (2 runs): within 300 s of its restart one group, a text each way |
| CR6 | `cr6_links` | Each asks through the other's public link, or one through a link and the other through an `ask` invitation; both orders (4 runs): within 300 s one contact each way without a decision, a text each way. And Alice, whose lanes hold one key each and seven contacts, with Bob's request waiting (`ask`): she asks him, which takes her last lane, so his request stays listed though she asked for him; once Bob has accepted hers it is not listed, accepting it is refused `already_contact`, and it is deleted within 300 s of that; one group, a text each way |
| CR7 | `cr7_random` | 20 seeds: random policies, a gap up to 15 s, loss up to 40 %, duplicates up to 20 %, jitter up to 3 s, up to four restarts or cuts (≤ 120 s) at random times; in about half of them one of the two had asked the other before, through an `ask` invitation or a link, and gave that up within 20 s, the other having accepted it before, after or not at all (each user then accepts any request shown): within 2 h one contact each way, a text each way; both accepted in at least one run; a request given up and one accepted by then in at least one run each |
| CR8 | `cr8_request_given_up` | X asks Y (`ask`), Y's node has the request, X gives it up (block, unblock); then Y asks X. X's invitation `auto_accept`, or `ask` and accepted a minute later; without and with another open request of X (to an invitation Y revoked); both orders (8 runs): within 300 s one 1:1 group and no open request or claim at either, X the inviter in both contact rows, X's request still `rejected`, a text each way; Y rolled its acceptance back in every run |
| CR9 | `cr9_asks_again` | X gave up its request, Y accepts it afterwards; X asks again at once, through another invitation, a link, or the same link, this last also with both requests made within one second; both orders (8 runs): Y gets `EnrollmentFailed` `request_replaced` for the first, the new request is shown, accepted, and makes one contact, one group within 300 s, a text each way. And one link used again (5 runs) after the request was given up, timed out (15 days), was rejected, or both removed the contact, established or with its group not made yet: Bob's state `requested` again, the request listed at Alice, once accepted `established` with a new group within 300 s; while the first request is open, or Alice is a contact, using the link again asks nothing. Two requests of Bob's, through an `ask` invitation and through a link, either first (2 runs): after the second only it is listed; a late copy of the first changes nothing, accepting the first is refused `no_pending_request`; the second makes the contact. Bob's request through an invitation Carol gets is answered `consumed`, his `ACK`s lost; he asks through another (`ask`); the first answer ends, 120 s later Alice accepts: one group within 300 s. A one-time invitation asked through before: refused `invitation_used` |
| RV1 | `rv1_revoked_let_through` | Alice's lane holds Bob and Dave, contacts, and a group of the three. Bob writes five texts in the 1:1 group and one in the group of three; the network holds them back; Alice revokes Bob (or blocks him); then her node is handed those datagrams as if the router had let them through: all from the Destination Bob had, those of the 1:1 group also from another Destination. No text of them in Alice's store, no event, `dropped_revoked` at least once per text; Alice and Dave still exchange a text each way |

Rows N1 … N5 (Patch A) run over the extended vectors of
`contact.v1.json`: `ENROLL_RESP` with `o` (one valid object, one more
binding) and six more refusals (`o` of 31 bytes, with the top bit set, of
small order (two), with `consumed`, added to a signed answer): 16 valid, 109
refused; every earlier vector unchanged.

Evidence: `crates/ci/core-evidence.sh` C1 lists the ten tests and C8 the
lines `CR1 ` … `CR9 `, `RV1 ` in `p3-report.txt`. The stand is unchanged
(P1 … P13) and must still pass with D4's node.

**Met** in CI run [51305656262](https://github.com/kidulinim/inim/actions/runs/51305656262)
(commit `4f004f3`): CR1 … CR9 and RV1 PASS in job `core` (C1–C9 ok, 288
tests); in job `p4-stand` (P1–P13 ok, every stand at its first attempt)
SD1 … SD11, TS1 … TS23 and NE1 … NE7 PASS with D4's node and fork `0001` …
`0024`. No criterion of D4 changed after its first CI run.

### Patch D10.1 — a person found by npub; what a later request of a contact means (job `core`)

Criteria fixed on 2026-12-23, before the first run. The request box of
[ADR-024](../adr/ADR-024-discovery-by-npub.md) on the simulated network
(ADR-005 "Implementation notes (patch D10)"). The floodfills are a model
(`inim_node::sim_netdb`) of the rules measured on the code of i2pd and Java
I2P (ADR-024 "Facts"): i2pd keeps the largest `published` until its own
term, whatever the clock says; Java refuses what ends more than 16 minutes
ahead and says nothing; both can be lost. No register row closes: AC-P4-D10
and AC-T-32 wait for the stand (patch D10.2).

"Found", "seen": the request stands in `enrollment_requests` of the person
looked for. "One contact": each an active contact of the other, the same 1:1
group and only that, the same SAS, no request, claim or search between them
open. "Emptied": no cell of the request in the newest records of any slot of
any day on the four nearest floodfills of either kind. No E8 where a row does
not say otherwise.

**The format** (`inim-wire`; frozen with this patch):

| Row | Test | Pass criterion |
|---|---|---|
| BF1 | `bf1_request_box_format` | a cell is 1 283 bytes, a record 3 851, a sealed request 1 123, a plaintext 1 024 whatever is in it; the largest texts (488 bytes) with the 168-byte reserve fit 1 022 bytes; five kinds of request round-trip and open with the owner's key only; another version, unknown key, term 0 or over 365 days, empty `z`, non-zero padding, a changed byte, a key that is no point: refused; every field and the owner's npub are under the signature; unknown keys in `z` are kept and signed; an unknown cell type survives a rewrite; eight different seeds per npub |
| BF2 | `bf2_request_box_vectors` | `vectors/box.v1.json` is what the code builds; its refusals give their categories; the independent checker (`crates/ci/box-vectors.py`: its own CBOR, BIP-340, ChaCha20 and NIP-44 v2, checked against the NIP's vectors) says `ALL OK` |

**Keeping a request in a box** (`inim_node::keeper`, without a node):

| Row | Test | Pass criterion |
|---|---|---|
| BK1 | `bk1_capacity` | n people look for one, each online three times a day for 15 minutes, a tenth of the floodfills lost every day; the owner reads once a day: of 10, at least 99 % seen by the 2nd reading and 99.9 % by the 7th; of 20, at least 95 % by the 3rd; of 50, at least 85 % by the 7th |
| BK2 | `bk2_a_week_ahead` | one session of five minutes: the request is there on each of the seven days after it at 0, 6, 17 and 23 h, not on the eighth; four days left ahead: nothing new is put; three left: up to a week again; the same day twice: nothing; no day after the term |
| BK3 | `bk3_refused_and_attacked` | (a) records of tomorrow refused: `TodayOnly`, there today; a week ahead at the next run after they are taken again; (b) long records refused: `Blocked` within 10 minutes, the short record on Java within a minute, kept for 30 minutes and gone 20 minutes later; (c) 3 of 8 slots locked by an attacker: kept, 8 of 8: `Blocked`; (d) wiped at noon: back at the next session; (e) one of four floodfills locked: kept; (f) none answers: not called blocked, kept within 10 minutes once they do. Never two copies of a day in one slot |
| BK4 | `bk4_wiped_and_neighbours` | two put at the same moment (40 runs): both seen on all eight days; one wiped, also when closed in the middle: gone from every day, the neighbour's there; wiped at any moment of the first minute of putting (every 1.7 s): nothing left on any day; wiped while a neighbour puts (every 0.8 s of 24 s): only the neighbour's there; without a network the wipe waits, at most 80 actions in 20 minutes |

**Two nodes:**

| Row | Test | Pass criterion |
|---|---|---|
| BX1 | `bx1_found_by_npub` | Bob's node reads nothing until told to (3 h); switched on: Alice's request, with her name and note, within 10 minutes; not a datagram and no event to her before he accepts; accepted: one contact within 5 minutes, a text each way, the box emptied within 10 minutes, her enrollment Destination closed. Carol, rejected: not told, not listed again, her texts deleted; blocked: a new request of hers not listed |
| BX2 | `bx2_live` | both online, Bob's screen shown or his npub just copied, 16 runs with random times: seen within **5 minutes**, contact within 5 more; the readings stop after 15 minutes at the screen, 30 after copying, at once when it is closed |
| BX3 | `bx3_never_online_together` | Alice puts it and goes; Bob comes **on the sixth day**: seen within 10 minutes; he accepts and goes; two days later both are online: one contact within 15 minutes, a text each way |
| BX4 | `bx4_long_records_refused` | records of tomorrow refused: `TodayOnly`, seen the same day; long ones refused: `Blocked` and its event within 15 minutes, `search_now` and Bob's screen: seen within 5 minutes through Java; the same at once after `search`; no network at all: not called blocked |
| BX5 | `bx5_refused` | a foreign signature, a request for another npub, changed words, one sealed to another, noise, one from the future, one that is over, Bob's own npub: none listed, each counted. The invitation of a request used by Mallory first: no claim, no contact, and Bob still uses it |
| BX6 | `bx6_ten_at_once` | ten people look for one and go; a tenth of the floodfills lost a day: all ten seen **within two days** |
| BX7 | `bx7_attacker` | an attacker with the slot keys finds neither the seeker's npub nor its words nor its address in any cell, no one-time key twice; the box wiped on all days: Bob sees nothing, and sees the request the next day; 24 valid requests of fresh npubs at a time: 20 an hour, at most 100 waiting |
| BX8 | `bx8_looking_for_each_other` | both look for each other 0 … 60 s apart, either first (12 runs): one contact within 10 minutes without a decision, both boxes emptied; by turns, sessions of 12 to 22 minutes at random times of day (6 runs): one contact, a text each way; one withdraws its own and accepts the other's (2 runs): one contact; looking for somebody whose request waits accepts it. Alice asks by a link and looks for him beside it, he accepts the link's: that enrollment goes on, her cell put back afterwards is not listed. Her withdrawn request found while his own, later one is with her: not listed, accepting it refused |
| BX9 | `bx9_readings` | two weeks of 90 sessions day and night: **at most one reading of the own box a UTC day** without the user, today's slots only, at least 10 days read, never in one action with others' boxes and at least 4 minutes (less the answer's 10 s) from them, also after a `search_now` in the first minute; running through: once a day, spread over two hours after midnight; **off: none**, whatever is shown, after a restart too; hourly: 22 to 30 a day |
| BX10 | `bx10_term_and_renewal` | a term of two days: cells for three days only, `Expired` and its event, gone at Bob; a renewal takes the old one's place, waiting (one request, the newer) or accepted (no second question, one contact); an older one brought back: stale |
| BX11 | `bx11_later_versions` | a request with an unknown extension is listed; a cell of an unknown type is skipped by the reader and kept by the writer in all eight slots, today |
| BX12 | `bx12_crashes` | a crash at each of eight points of either side, started again 20 s later: one contact within 40 minutes, the box emptied; withdrawn and closed 0, 2 and 6 s later (3 runs): emptied within 20 minutes of the next start, the invitation `revoked` |
| BX13 | `bx13_away_for_weeks` | accepted while Alice is away for 26 days: Bob's request made anew with a fresh KeyPackage (not before day 23), after a move of his lane rebuilt too; one contact within 20 minutes of her return, a text each way; the same when her answers were lost for 26 days |
| BX14 | `bx14_asks_again` | Alice, a contact, has a new device or has removed Bob; she asks by npub, by the link they met by, by a one-time invitation (6 runs): listed once with `again`; refused: not listed again after Bob's restart and further readings, a newer one is; asked by a link and by npub: one row, the newer; before the yes she is a contact without a revocation, a text to the old group is taken; a crash after the old access is revoked: listed still; accepted, with a crash of whoever makes the group before it and of whoever waits for it: a new 1:1 group within 10 minutes, a text each way in it (in the runs `removed` from the very Destination that was revoked), another SAS. Its invitation revoked meanwhile, or 14 days after it came to a link: not listed, not accepted. A request from before the two met another way, put back into the box: not listed |
| BX15 | `bx15_limits_and_other_ways` | refused: own npub, a key that is no point, a term of 0 or over 365 days, 489 bytes of text, a blocked npub, a contact; 32 searches beside 8 invitations, no 33rd, a renewal needs no room; blocking, a contact made by a link and `revoke_invitation` end a search; a waiting request of a blocked npub is deleted |
| BX16 | `bx16_random` | 20 seeds of 10 to 23 random steps (search, withdraw, accept, reject, link, give up, remove, move, close, restart, cuts, losses to 15 %, floodfills lost); then both stay online and do what people would: within 5 h nothing between them open, a group both have that carries a text each way, both boxes emptied |

**An enrollment given up under way** (the first expert's finding of
2026-12-23; `tests/crossed.rs`):

| Row | Test | Pass criterion |
|---|---|---|
| CR10 | `cr10_given_up_under_way` · `cr10_random` | Bob asks Alice by a link or an invitation, she accepts; she gives that up once he has taken her answer, or he does once she has made the group, whose Welcome does not arrive; whoever gave up (blocked and unblocked, or removed the other) asks the other by a link, an invitation or npub (12 runs): within 300 s one contact each way and one 1:1 group at both, nothing open, **nothing listed for a decision**, a text each way. A request a second ahead of its sender's own acceptance (12 runs, at least one such): not taken for a sign of that. Her answer to the request she gave up on, arriving after her own was accepted: dropped, his acceptance stays. `migrate_lane` while a crossing is open: `lane_busy`; afterwards it moves. At random (60 seeds): either gives up at any moment before the enrollment is established, up to three times, and asks again, losses to 40 %, restarts: within 2 h nothing open and a group both have that carries a text each way |

`netdb_types` (`inim-transport-api`): the payload is a record's length, the
outer layer around it gives INIM's one LeaseSet length; `Debug` of A8, A9
and E11 shows no seed and no payload.

Rows of earlier patches run unchanged, but for two places. A discovery role
is gone from ADR-025, so T4, TU1 and EN7 refuse lane 9 in its place. And
LK1's request of an existing contact at another link, made up by the test,
now carries the time of that contact's own request instead of the present
one: it is dropped as before, while one later than the contact asks to be
added again since this patch (BX14); that is the rule both experts agreed on
for what D4 had left open.

Evidence: `crates/ci/core-evidence.sh` C1 lists the 25 tests and C8 the lines
`BF1 `, `BF2 python: ALL OK`, `BK1 ` … `BK4 `, `BX1 ` … `BX16 `, `CR10 ` in
`p3-report.txt`. The stand is unchanged (P1 … P13) and must still pass with
D10's node.

**Met** in CI run [51442106032](https://github.com/kidulinim/inim/actions/runs/51442106032)
(commit `398e076`, the last of four pushed together: D10.1 is `cdb2a2b`, the
correction of BX13 `2aaebde`): BF1, BF2, BK1 … BK4, BX1 … BX16 and CR10 PASS
in job `core` (C1–C9 ok, 313 tests); in job `p4-stand` (P1–P13 ok)
SD1 … SD11, TS1 … TS23 and NE1 … NE7 PASS with D10.1's node and fork `0001`
… `0025`. One criterion changed, before the first CI run: BX13's request is
made anew not before day 23, not 24.

Time of job `core`: its tests alone took 97 minutes in CI run 51305656262,
against 34 on a faster runner the day before (run 51090900172), with a limit
of 150 for the job. The limit is 240 now (the first expert). And the
simulated network makes a node's two empty databases once per name and test
process and copies them: the engine's migrations over SQLCipher were most of
the time of rows with many networks (`request_box.rs` 1 490 s before, 193 s
after, the same machine). Nothing else about the rows changes: a new node
starts with the same schemas and nothing in them.

### Patch D10.2 — a person found by npub on the fork stand (job `p4-stand`)

Criteria fixed on 2026-12-24 with the second expert, before the first CI
run. Test: `crates/inim-transport/tests/stand_box.rs` (`stand_box`), nodes
and transports as in WP4's and WP3's rows (`stand_support`, which now hands
A8, A9, E10 and E11 between them as well), the fork's four routers on a fresh
stand of their own. The person looked for is on `srv`, who looks for it on
`cli`; every row has people of its own; the boxes are `off` as a node begins
and set by the row. With these rows AC-P4-D10 and AC-T-32 close; the question
at a person's first start (ADR-024 "Defaults and switching") is the app's (Phase 7; the
close-out writes it into AC-P7-D01, so that it is not lost), here it is the
default (off) and the switch.

**Another day.** The nodes' clock is set on by whole days or hours, never
back, and two who meet are on the same day when they do; the actions carry
that day, and i2pd's floodfills keep a record put for a day to come and give
it out under that day's key. The routers' clocks, and with them the
LeaseSets of the Destinations, stay in today: the seeker's LeaseSet of
before would be there still for whoever is "five days later", so SB1 waits
until it has run out (11 minutes after he went).

**Contact**: an active contact each way, the same single new 1:1 group at
both, the same safety number (SAS), no request, claim or search between the
two open. **Texts**: one each way in that group, each there exactly once
within 300 s. **A reading**: the node asked for its own box and at least one floodfill
answered; where none did it asks again by itself (up to three times, ten
minutes apart), which is why what the node does by itself has 900 s.
**Empty**: no occupied cell in the newest record of any of the
eight slots on any of the eight days, read by a transport without a node
(within 600 s).

| Row | Pass criterion | AC-T-32 |
|---|---|---|
| SB1 | Alice's box `daily`; she reads it and goes. Bob, who has her npub alone, looks for her: `kept` within 300 s; he goes. On the sixth day Alice comes: her node reads the box once, by itself, without the screen, and has Bob's request (`by_npub`, his npub) within 900 s; until she accepts, her node hands no A5 and no A7: nothing leaves for him. She accepts while he is away: no conversation for a minute. Bob comes on that day: contact within 900 s, texts, his search `found`, her box empty | found by npub alone, then messages both ways; the sixth day |
| SB2 | Alice and Bob look for each other at the same moment, both at the screen: one contact within 600 s, no request waiting at either, both searches `found`, the same safety number, texts, both boxes empty | two who look for each other |
| SB3 | In Alice's box lie: a request that names Bob and is signed by Mallory; one of Bob's to Mallory, sealed to Alice; one of Bob's with other words than he signed; a real request of Bob's copied out of another person's box; noise of a request's length. She reads all five (`box_signature` ≥ 4, `box_request_shape` ≥ 1) and none is in her list. Bob's own then is there alone within 300 s. Mallory, who got the whole invitation of it and asks Bob with it first, is dropped by Bob's node (`enroll_not_for_requester`), no claim, no contact, no conversation. Then Alice accepts: contact within 600 s, texts | foreign signature, another npub, the invitation in other hands |
| SB4 | Somebody who knows the npub holds all 64 slots of today and the seven days ahead on both floodfills: records under each day's own key with a `published` past the end of that day, which nobody can outdo. Bob's search is `blocked` within 600 s, with the event; nothing in Alice's list. Meanwhile an invitation and a public link of hers each make a contact (420 s; 300 s for the request and 420 s for the contact). On the first day the attacker did not reach, Bob's node puts the request by itself (`kept` within 900 s of its start), Alice's daily reading has it within 900 s of hers | an attacker holding the slot keys |
| SB5 | Ten people put requests of two days' term into one box (the node's keeper, `inim_node::keeper`, over a transport): the readings of the first day and of the next have all ten in Alice's list, each `by_npub` and from one of the ten | ten seekers within two days |
| SB6 | One Alice alone. As her node begins the box is `off`: in two days, then at the screen and with her npub copied, no reading. `daily`, over three days: one reading on the day it is switched on and on each day after it (the last may still have its own to come), never two, each of her own slots and of that day only, answered by the router. `off` again: at the screen, over two days, over a start, at the screen, over two days more: no reading | one reading a day without the user, none when off; off by default |
| SB7 | A cell of a type this version does not know lies in every slot of today. Bob's request is seen within 300 s, the unknown cells passed over. He looks again while it waits: the first is `withdrawn`, the second alone in her list within 300 s, with its words. He withdraws it: nothing of his is left on any day (empty but for the unknown cells). He looks a third time: alone within 300 s, `kept` within 300 s; the unknown cell is still in all eight slots, beside his | a renewal replaces the old request; what a later version writes does no harm |
| SB8 | SB2's two. Bob removes Alice (`router_confirmed` within 180 s) and looks for her: his request is there within 300 s, marked `again`; until she accepts nothing changes at Alice: contact, conversation, safety number, his lane key on her allowlist. She accepts: a new conversation within 600 s, texts in it, another safety number, box empty. In the A4 of both lanes the other's lane key goes and comes back | (plan, D10.2) removed and added again from the same Destination |
| SB9 | What only other floodfills do is put between node and transport by the test. (a) Every A8 for a day to come is answered as sent and goes nowhere, as Java I2P does: `today_only` within 600 s, with the event; Alice, who switches her box on that day, has the request within 300 s. (b) A8 for i2pd's floodfills are answered as sent and their A9 with "none", the actions for Java's go to the stand's: both at the screen, the request at Alice within 300 s; `blocked` within 600 s, with the event | records ahead refused: told, and the live way works; live within 5 minutes |
| SB10 | Alice is at the screen. Bob's router is not there yet when his node starts and he looks for her at once; the router comes when his transport has answered the first operation with zeros (counted, at least one). The request is in her list within 300 s of `search` | live within 5 minutes |

Beside SB9 stands the measurement with a real Java I2P 2.14.1 floodfill
([f13-netdb.md](f13-netdb.md) §9): it keeps a record of today and gives it
back, and confirms one of three days ahead and does not keep it. SB10 needs
P5.2 (row BX17: an operation that reached nobody is tried again after 30 s
while somebody waits); without it the next try comes after five minutes and
the row fails, as measured before.

The path through `inimd` and `inim` is NE8 and NE9 (WP3 patch 7), the terms
of 30 days and up to a year NU10.

Evidence, `p4-evidence.sh` **P16**: `p4-box.txt` exactly SB1 … SB10 in this
order, each PASS; `stand_box ... ok`, `1 passed`, no FAILED; its stand
started in one or two attempts; `box rc=0` (`validation: P1-P16 ok`). A
midnight guard of 70 minutes stands before the part.

**Met** in CI run [51684346316](https://github.com/kidulinim/inim/actions/runs/51684346316)
(`build-core`) on `47a629b`: C1 … C9 (385 tests), P1 … P16 ok, every stand at
its first attempt; no criterion changed after its first CI run.

## WP5 — `inimd` runs the router and the node (`crates/inimd`, `crates/inim-cli`)

Two patches: **5a** the router as `inimd`'s child (spec §7.8, ADR-008;
design: [p4-router.md](p4-router.md)); **5b** the node and the transport
inside `inimd`, the RPC methods and CLI commands of plan §4. The end-to-end
runs of WP6 verify the whole; each patch has its own rows.

### Patch 5a — the router under `inimd` (jobs `core` and `p4-stand`)

Criteria fixed on 2026-12-20, before the first run. No register row closes
with 5a alone: it carries **AC-P4-D07**'s groundwork (WP6 runs the E-9
audit over `inimd` and its router) and spec §7.8's reseed options (a), (b),
(c).

`inimd` as built for this patch: with `--router` it starts the router once
the profile is initialized (at start or after `initialize`), whether the
profile is locked or not; it writes `router/i2pd.conf` at every start (§2 of
the design), runs the router in its own process group with an empty
environment, calls it ready when both sockets exist and the control channel
answers `hello` and `transit.get`, checks it every 30 s, kills it after three
failed checks, restarts it after 1, 2, 4 … 60 s, stops a router an earlier
`inimd` of the profile left running, and stops its router with SIGTERM
(SIGKILL after 10 s) when it stops. Unit rows (job `core`; C1 lists them):

| Row | Pass criterion | Test |
|---|---|---|
| RU1 | the I2P network's configuration, line for line: `log = stdout`, `loglevel = error`, SSU2 and NTCP2 on and NTCP2 published, `notransit = false` and `share = 50` (headless and desktop), the eight F-7 options false, I2CP and the control channel on `router/i2cp.sock` and `router/ctl.sock` of the profile, `reseed.verify = true`, `certsdir` (default: `certificates/` next to the router); with `--router-hidden` (F-14) `notransit = true` and `trust.hidden = true`; and the same plus exactly one of `reseed.file` (`.su3`), `reseed.zipfile` (`.zip`), `reseed.proxy` (`socks://127.0.0.1:9050`, `http://proxy.example:3128`, `socks://[::1]:1080/`); no `netid`, `host`, `reservedrange`, `nat`, `bandwidth`, exploratory length, `reseed.urls`, `tunconf`, `tunnelsdir`, `persist.profiles`; the same text twice | `inimd` `ru1_main_network_config` |
| RU2 | a test network (`--test-net 77`): `netid = 77`, `host = 127.0.0.1`, `reservedrange = false`, `nat = false`, `bandwidth = X`, exploratory lengths 1, `persist.profiles = false`, `ssu2.enabled = false`, `reseed.urls` empty, `reseed.verify = true`, the F-7 lines and both sockets; no certificates needed (none set when none are found); a `.zip` bundle as `reseed.zipfile`; netid 0 and 2 refused (usage); `--reseed-proxy` refused with it (usage). Since 2026-12-30: 300 profiles have 291 ports and more between them, all in i2pd's range, each the same one every time; one that somebody listens at is passed over, one that is only part of a connection is not; no `port` on the I2P network | `inimd` `ru2_test_network_config`, `ru2_a_port_of_its_own` |
| RU3 | refused before anything starts (since F-14 also `--router-hidden` alone): no `--router` → no router, and any other router option alone refused (usage, "… needs --router"); a router binary that is missing or not executable (start error); `--reseed-file` with `--reseed-proxy` (usage), a missing bundle (start error), a bundle not ending in `.su3` or `.zip` (usage), a path with `#` (start error: the configuration cannot hold it); a proxy that is not `http://` or `socks://` host:port (eleven forms: other schemes, no port, port 0 or 99999, user and password, a path, `#`, a bad IPv6 literal, a space, no host); on the I2P network with `.su3` reseeding (the servers or a proxy) and no `reseed/*.crt`: refused (start error) — with a `.zip` bundle allowed; a log level outside none … debug (usage); socket paths over 107 bytes or a profile path with `#` (start error) | `inimd` `ru3_refused_options` |
| RU4 | restart waits 1, 2, 4, 8, 16, 32, 60, 60 … s; the command line of a leftover router is recognized only with the exact `--conf=<profile>/router/i2pd.conf` argument (not another profile's, not the text inside another program's argument, not an empty command line) | `inimd` `ru4_backoff_and_leftover` |
| RU5 | the router's output kept in memory: at most 16 lines of at most 512 bytes (valid UTF-8 cut), terminal colours removed, empty lines skipped; the reason of a failed start is the last `INIM fork …` text, else the last line | `inimd` `ru5_output_ring` |
| RU6 (F-14) | `info.transport.router`: `routers` as the router says it (a router before F-14: none); `problem` and its sentence only after 60 s without a connection: `no_routers`, `no_neighbours` (hidden, none it may connect to), `not_connected` | `inimd` `ru6_standing_and_problem` |

Rows with the fork's router (job `p4-stand`, `crates/inimd/tests/router.rs`,
after the WP3 stand stopped; the test-hook build of the run; each row its
own profile and `inimd`, the router on test network 77 without peers or
reseed server unless the row says otherwise; profiles initialized in key-file
mode):

| Row | Pass criterion | Limit |
|---|---|---|
| RD1 | `info.transport.status` `ready`; `router.implementation` `i2pd-inim`, network `test`, netid 77, reseed `default`, restarts 0; the router's command line is exactly the router binary, `--conf=<profile>/router/i2pd.conf`, `--datadir=<profile>/router/data`; its process group is its own pid, not `inimd`'s; its environment is empty; `router/` and `router/data` 0700, `i2pd.conf` 0600 with the test-network and F-7 lines, `reseed.verify = true` and both socket paths; `i2cp.sock` and `ctl.sock` are sockets, mode 0600, the user's; the transit state read back is enabled, 50 %, and `info.transit.applied` is true | ready 60 s |
| RD2 | an uninitialized profile: for 5 s `waiting_for_initialize`, no `router/` directory, no process with the profile's `--conf`; after `initialize` `ready` | ready 60 s |
| RD3 | the router listens on exactly one TCP port (NTCP2), none of 4444, 4447, 7656, 7070, 7654, 2827, 7650; it has no UDP socket (SSU2 off); its Unix listeners are exactly `router/i2cp.sock` and `router/ctl.sock`; since 2026-12-30: the TCP port is the one that `inimd` wrote | — |
| RD4 | SIGKILL to the router: a new router `ready`, the old pid gone, restarts 1, `last_exit` `ended by signal 9` | 30 s |
| RD5 | SIGSTOP to the router: a new router `ready`, the stopped one gone (killed), `last_exit` starting `unresponsive`, restarts 1 | 180 s |
| RD6 | `shutdown`: `inimd` exits 0, its router gone, no process with the profile's `--conf` | 20 s |
| RD7 | `inimd` SIGKILLed: its router still runs (own process group); a new `inimd` stops it (log "left over from an earlier inimd") and starts its own: `ready`, the old pid gone, `leftovers_stopped` 1, exactly one process with the profile's `--conf` | ready 60 s |
| RD8 | a process accepts on `router/ctl.sock` before `inimd` starts: the router is never `ready`, `last_exit` `exited with status 1 before it was ready`, `last_error` starts `INIM fork F-8:` and says "another process listens"; the restarts come 2 s (1.8 … 3.5) and 4 s (3.8 … 5.5) apart; once that process is gone and the path removed, `ready` | 3 restarts 30 s; ready 30 s |
| RD9 | the I2P network's configuration (`--router-certs` = the run's `contrib/certificates`, `--reseed-proxy socks://127.0.0.1:<a closed port>`): `i2pd.conf` holds `ssu2.enabled = true`, `reseed.verify = true`, `certsdir` (canonical), `reseed.proxy`, no `netid`, no `reseed.urls`; while it starts `info` shows a router line about the reseed; `ready` without a restart (network `main`, netid 2, reseed `proxy`, transit enabled 50 %); every reseed download (at least 10) was refused by the proxy (router log, level info); from the start until 20 s after `ready` the router has no TCP connection to an address other than loopback; then one TCP listener (none of the stock ports), one UDP socket (SSU2), the two Unix listeners | ready 300 s |

Each row prints `WP5 RDn PASS …` into `p4-wp5.txt` with its measured facts.
Evidence: `p4-evidence.sh` **P10**: rows RD1 … RD9 in this order, each PASS;
the nine tests ok, `9 passed`; `wp5 rc=0`; `wp5_leftover_routers 0`
(`validation: P1-P10 ok`). `core-evidence.sh` C1 lists RU1 … RU5.

**Met** in CI run [50668837916](https://github.com/kidulinim/inim/actions/runs/50668837916)
(commit `85c3941`; results: [p4-results.md](p4-results.md)): RU1 … RU5 in
job `core` (C1–C9 ok, 251 tests), RD1 … RD9 PASS in job `p4-stand` (P1–P10
ok; WP3's TS1 … TS22 PASS in the same run). No criterion changed after its
first run.

### Patch 5b — the node and the transport inside `inimd` (jobs `core` and `p4-stand`)

Criteria fixed on 2026-12-21, before the first run. Design:
[p4-node-host.md](p4-node-host.md). No register row closes with 5b alone:
WP6 (a) runs the whole path on the stand (rotation, revocation, links, lanes
with the E-9 audit) and WP6 (b) on the real network (AC-P4-D07); 5b is the
host they run in.

`inimd` as built for this patch: with a router (its own, `--router`, or an
attached one, `--router-i2cp` and `--router-control`) it runs the profile's
node and transport on one thread while the profile is unlocked and has an
identity; it stops them before the profile locks (explicit, idle, shutdown);
it serves the node methods of the design's §6 and keeps this run's events in
memory for `wait_events`. Rows without a network (job `core`; C1 lists the
tests; each `inimd` is attached to socket paths where nothing listens):

| Row | Pass criterion | Test |
|---|---|---|
| NU1 | refused with status 2 before a daemon starts: `--router-i2cp` or `--router-control` alone; both with `--router`; a relative path; `--session-option` without `--test-net`; `--test-net 2` or `0` with an attached router; `--session-option` `inim.allowlist=false`, `a=b c`, `x`, the same key twice; `--router-loglevel` without `--router`; `--session-option` without a router (13 sets). The option rules alone: keys of letters, digits and `. _ -`, never `inim.*` or `i2cp.*`, values non-empty without spaces or control characters and at most 4096 bytes, `explicitPeers` values with `~ = , -` kept. Attached with `--test-net 77` and two options: `info.node` `stopped` (no profile yet), `router` `attached`, the socket path given, `session_options` the two key names. Without a router: `info.node.state` `not_configured`; `invite.list`, `contacts.list`, `requests.list`, `link.list` answer `no_router`; `wait_events` answers no events, `next` 0 | `nu1_options`, `session_option_rules` |
| NU2 | `invite.list` answers `not_initialized` before `initialize` and `no_identity` after it (node `stopped`); after `generate_identity` the node is `running` within 30 s with the identity's npub, `starts` 1, and event 1 is `node.started` with that npub; `inim.db` and `engine.db` do not start with the SQLite plaintext header; `lock`: node `stopped`, event `node.stopped` reason `lock`, `invite.list` answers `locked`; `unlock` (key file): `running` within 30 s, `starts` 2, the invitation made before the lock listed; `shutdown`: exit 0, and the log says the node stopped before the profile locked; a new `inimd` of the profile (key file: unlocked at start) has its node `running` within 30 s without any node request, same npub, the invitation listed | `nu2_lifecycle` |
| NU3 | two profiles A and B: `invite.create` (default) — URI `inim://i/…`, `expires_at` 600 s (± 2) after a moment inside the call, `auto_accept` false, state `outstanding`; lifetime 0 and 8 days refused (`refused`, reason `invitation_lifetime`); `auto_accept` true kept; `invite.list` two; `invite.state`; an unknown id `not_found`, a malformed id or an unknown field `invalid_params`; B's `invite.preview`: inviter A's npub, the id, `link` false, name `{text: "Alice", untrusted: true}`; A using its own invitation refused; B's `invite.accept`: id, inviter A, and the state `enrollment.state` gives; `enrollment.state` with another inviter `not_found`; a broken URI `refused`; `link.create` (no expiry), `link.list` (state `active`, waiting 0), B's preview says `link` true, `link.revoke` → `revoked`, an unknown link refused; `blocklist.add` B (not a contact: `revoked` false), listed, removed; blocking one's own npub refused (`own_npub`); a hex npub `invalid_params`; `contacts.list` and `requests.list` empty; `contacts.rename` of a non-contact `not_found`, a petname with an escape character `invalid_params`; `contacts.revocation` and `enrollment.sas` of a stranger `not_found`; `send_message` to B's npub `no_conversation`, to an unknown group `not_found`, to a non-id `invalid_params`, an empty text `invalid_params`; `messages.list` with B `no_conversation`; `offers.policy` `ask`, set to `never` and read back, `maybe` `invalid_params`; `offers.list` empty; `offers.accept` of a stranger refused (`no_such_offer`); `describe` lists the 27 node methods and the 8 new error codes; `step_errors` 0. Unit: ids are 32 hex digits, npubs `npub1…` only, a key that is not a point is shown as `hex:…`, never a panic; petnames trimmed, 1 … 64 characters, no control characters | `nu3_methods_offline`, `ids_and_npubs_parse_strictly`, `petnames` |
| NU4 | `wait_events`: `run` 16 hex digits, `reset` and `gap` false, ids from 1, `next` the last id; nothing new: the call waits its whole `timeout_ms` (1500 → at least 1400 ms) and answers no events, `next` unchanged; a waiting call (30 s) wakes within 10 s when the profile locks, with `node.stopped`, the next id; another log's `run` → `reset` true and the events from the oldest one kept; `limit` 1 → one event; a negative `since` `invalid_params`. Unit: the log numbers from 1, keeps 100 000 events and none that is 30 days old, says `gap` once events after the place were dropped and not otherwise (amended, below) | `nu4_events`, `event_log_window` |
| NU5 | key-file profile with `lock_timeout_s` 15: the first node request after `generate_identity` answers once the node has opened, the node `running`; a node request every second for 20 s keeps it unlocked with the node `running`; with only `wait_events` calls it locks 14 … 20 s after the last node request: event `node.stopped` reason `idle_lock`, profile `locked`, node `stopped`; `unlock`: `running` within 30 s (amended, below) | `nu5_idle_lock` |
| NU6 | six clients at once, 40 requests each: core reads (`info`, `list_audit_log`), a core write (`export_identity` unconfirmed — audited, answered `confirmation_required`), node reads (`contacts.list`, `invite.list`), a node write (`offers.policy` alternating): all 240 answered as expected, none with another error; `step_errors` 0 | `nu6_concurrent_calls` |
| NU7 | through `inim` (`daemon start --router-i2cp … --router-control …`, key file): after `identity generate` the node is `running` within 30 s and `inim info` shows `node       running (router attached)`; `invite create --ttl 1h --name Me` prints the URI, then `id <32 hex>`; `invite list` (JSON) has it, `auto_accept` false, `expires_at` 3600 s after a moment inside `invite create`; `--ttl 10x` exit 2; `--ttl 8d` exit 1 (refused by the node); `contacts list` prints `no contacts`; `send --to <own npub> --stdin` exit 1 with `no_conversation`, `send` without a text exit 2; `link create` prints a URI; `offers policy` shows `ask`; `events` prints a `node.started` line; `events --follow` (JSON lines) prints `node.stopped` reason `lock` when the profile is locked; then `contacts list` answers `locked`. Unit: lifetimes `600`, `10m`, `24h`, `7d`, `30s`; `0`, `10x`, `1.5h`, overflow refused; text shown in a terminal has control characters and the bidirectional overrides U+202A … U+202E, U+2066 … U+2069 escaped (`\u{1b}`), other characters kept | `nu7_cli_node_commands`, `cli_ttl_and_clean` |
| NU9 | (added 2026-12-22, below) key-file profile with `lock_timeout_s` 1: a node request being served for 4 s keeps it unlocked; once it is answered the profile locks by itself, not before 1 s after the answer | `nu9_idle_lock_waits_for_a_request` |

**Amendment of NU5 (owner decision 2026-12-21, after run 50829196489).** NU5
was "`lock_timeout_s` 3 … a node request every second for 6 s … locks within
8 s". In that run the node took 4.3 s to open on the runner (1.6 s locally):
the profile locked by idle 3 s after `generate_identity`, while the node was
still opening, and stopped the node 63 ms after it came up; the test polled
`info` (not activity) and never saw it running. The product behaved as
specified — the idle clock runs from the last owner request — the test's
timeout was shorter than the node's start. Now 15 s, 20 s, and the lock 14 …
20 s after the last node request. Locally with both cores busy: the node
opened in 3.2 s, the profile locked 15.7 s after the last request. Every
other row of 5b passed in that run (`p4-stand`: P1-P12 ok, NE1 … NE5 PASS).

**Row NU9 (2026-12-22).** The amendment above moved NU5's limit; the cause
stayed. Under a load made on purpose (every fsync, create, rename and unlink
25 ms longer on average, one in twenty up to 3 s; ten busy processes on two
cores) NU5 failed in 7 of 8 rounds: the node opened in 12 … 22 s, longer than
the 15 s, and the profile locked while the owner's request was waiting for
it. `inimd` counted a request as activity at its start only. Now it is
activity until its answer ([p4-node-host.md](p4-node-host.md) §3): NU5, its
criterion unchanged, passes 8 of 8 rounds under the same load; NU9 checks the
rule itself and fails without it. NU3 and NU7 measure an invitation's
`expires_at` against the time before and after the call, and NU7 waits for
the lines of `events --follow` (30 s) where it slept for a second: a slow
machine cannot fail them.

Rows on the stand (job `p4-stand`, `crates/inimd/tests/e2e_stand.rs`, on a
fresh stand of their own after WP5a's rows, started as WP3's in at most two
attempts; one test, the rows in order). Alice's `inimd` is attached to the
stand's router `srv`, Bob's to `cli`, both with `--test-net 77` and the
stand's session options (tunnel lengths 2, the two floodfills as explicit
peers); key-file profiles, identities generated:

| Row | Pass criterion | Limit |
|---|---|---|
| NE1 | both nodes `running`; Alice `invite.create` (1 h, `auto_accept`, name), Bob `invite.accept` (answer: inviter Alice); both get `enrollment.established` naming the other; each lists the other in `contacts.list` on lane 1; `enrollment.sas` on both sides six digits and equal; Alice's invitation no longer `outstanding` | established 600 s |
| NE2 | each has exactly one 1:1 conversation with the other (`contacts.list` `conversations`); a text each way (`send_message` by npub, answer `queued`) arrives exactly once (`messages.list`: direction `in`, author the sender, `untrusted` true); a `message` event naming the other on both sides | conversation 300 s; texts 300 s |
| NE3 | Bob `lock`s (node `stopped`); Alice sends a text to Bob (accepted); 15 s later Bob `unlock`s (node `running`); the text arrives exactly once | running 60 s; text 600 s after the unlock (*) |
| NE4 | Bob's `inimd` stops (`shutdown`, exit 0) and starts again: its node is `running` without any request (key file); the cursor of before holds: a program that goes on from it finds the same `run`, `reset` and `gap` false, higher numbers, and exactly the events after it, each once, `node.stopped` and then `node.started` among them; a text each way arrives exactly once (amended, below) | running 60 s; texts 600 s (*) |
| NE5 | both `inimd` stop (`shutdown`): exit 0; the stand's routers `srv` and `cli` still accept on their control sockets (an attached router is not touched); neither log has a panic | 40 s each |

(*) A Destination opened again (lock and unlock, a restart) has no ECIES
state; the other router keeps its session with it and takes a new one only
when that session is 120 s old (i2pd `ECIESX25519_RESTART_TIMEOUT`), or
restarts it itself when it sends after 90 s without receiving on it
(`ECIESX25519_INACTIVITY_TIMEOUT`); until then the reopened side cannot
decrypt what it is sent (its router logs "Flags/static section AEAD
verification failed", the other "session … already exists"). The node's
retries come 3 s × 2ⁿ⁻¹ ± 20 % apart, the 8th attempt 305 … 457 s after the
first. Local runs before the criteria were fixed: 288 s and 138 s after an
unlock, 200 s and 293 s after a restart, and once more than 300 s after a
restart (the attempt after the session was replaced came later); hence 600 s,
as WP3 allows 420 s after a router or core restart (TS4 … TS6).

**Amendment of NE4 and NU4 (owner decision 2026-12-25, with Phase 6 patch
P6.2b, before its first CI run; asked for by the third expert, agreed by the
first, whose rows they are).** NE4 was "… the old run's cursor gets `reset`
true …"; NU4 was "… another run's `run` → `reset` true and the events from id
1 …" and "Unit: the log numbers from 1, keeps `EVENT_LOG_CAP` (10 000) events,
says `gap` once older ones were dropped and not otherwise, and a new log has
another `run`". They described the log of Phase 4, which lay in memory and
began anew with each `inimd`: how it was then, not what was wanted; events
that outlive `inimd` were left to Phase 6
([p4-node-host.md](p4-node-host.md) §1), and AC-P6-D03 asks for them. With
P6.2b the log lies in the profile's database (ADR-015 §10), and a program goes
on where it was. What else the two rows ask for is as before, the 60 s and the
texts of NE4 among it, and so is NU5, which reads `node.stopped` while the
profile is locked.

NE4 is a clean restart. Of an `inimd` that is killed less is promised: events
of messages are neither lost nor told twice, for the others there is `resync`
(rows EL2 and EL3 of [p6-test-matrix.md](p6-test-matrix.md)). That another
profile's log has another `run` is in row EL1. Phase 4 is not opened again:
AC-T-11 and AC-MVP-06 name NE4 for its texts, the identity and the Destination,
not for the cursor; CI run
[51731325096](https://github.com/kidulinim/inim/actions/runs/51731325096)
stands.

The test writes `WP5b NEn PASS …` (or `FAIL`) with its measured facts into
`p4-wp5b.txt` and the two `inimd` logs into `wp5b/`; the routers' logs are
kept when the test fails (`wp5b-routers.tar.gz`). Evidence: `p4-evidence.sh`
**P12**: rows NE1 … NE5 in this order, each PASS; `stand_wp5b ... ok`,
`1 passed`, no FAILED; the stand started in 1 or 2 attempts; `wp5b rc=0`
(`validation: P1-P12 ok`). `core-evidence.sh` C1 lists the NU tests.

**Met** in CI run [51124962007](https://github.com/kidulinim/inim/actions/runs/51124962007)
(commit `7c5512d`; results: [p4-results.md](p4-results.md)): NU1 … NU9 in job
`core` (C1–C9 ok, 277 tests), NE1 … NE5 PASS in job `p4-stand` (P1–P13 ok).
NU5 as amended by the owner on 2026-12-21; NU9 was added on 2026-12-22.

### Patch 5c — `invite.revoke`; a text after an unlock or a restart with `HELLO` (jobs `core` and `p4-stand`)

Criteria fixed on 2026-12-22, before the first run. On WP4 patch D3
(`revoke_invitation`; `HELLO` when a lane opens and the reset it brings,
ADR-005 "Implementation notes (patch D3)"); one run of record with D3 on the
commit on top. `inimd` adds `invite.revoke {id}` and `inim invite revoke
<id>`; `invite.list` shows a revoked invitation as `revoked` with its
`revoked_at` (the node stores it as `expired`, migration `0009`); `info.node`
shows the node's counters (counts only). NE3 and NE4 keep their criteria
(600 s); NE6 and NE7 are the rows `HELLO` was made for (the 5b design's §8).

**NE6 and NE7 count from the first E3 of Bob's lane** (changed on 2026-12-22,
before the first CI run; the first form allowed 60 s from the unlock and from
the start). A `HELLO` leaves at that E3 (ADR-005 D3 note 1), as row HL3
measures it on the simulated network. The time to it is the router's own
publication — tunnels, the store, a wait of at least 20 s when the LeaseSet
changed meanwhile (`PUBLISH_MIN_INTERVAL`), the read-back 5 … 7 s later —
which neither D3 nor 5c changes: 10 … 47 s on the first expert's stand,
45 s once on the second expert's, where NE6 then took 45.3 s of its 60 s with the `HELLO`, the reset and the text inside one second. That
E3 has a limit of its own (180 s), and both times are reported. Each row
still fails without its `HELLO` (two control runs on the first expert's
stand with the sending switched off, 2026-12-22): NE6 no text 60 s after the
E3 (98 s after the unlock); NE7, with NE6's `HELLO` sent and only the
restart's not, the two texts not there 60 s after the E3 (77 s after the
start). NE7 follows NE6 by 10 s instead of 75 s from the
unlock: D3's final limit is one reset per contact in 5 s, not in a minute,
and the short time keeps the session that Alice's router holds with Bob's
lane younger than the 120 s after which i2pd replaces it without a `HELLO`.

| Row | Pass criterion | Test |
|---|---|---|
| NU8 | a profile with its node `running` (attached, no network): `invite.revoke` of an outstanding invitation answers its id and state `revoked`; `invite.state` `revoked`; in `invite.list` it is `revoked` with a `revoked_at`, another invitation still `outstanding` with none; the same id again: `refused`, reason `not_outstanding`; an unknown id: `refused`, reason `unknown_invitation`; a malformed or missing id: `invalid_params`; `describe` lists `invite.revoke`; `step_errors` 0; after `inimd` restarts (key file), still `revoked` in `invite.state` and `invite.list`. Through `inim`: `invite revoke <id>` prints `<id> revoked`, `invite list` shows it `revoked`, a second `invite revoke` exits 1 with `refused`, reason `not_outstanding` | `nu8_invite_revoke`, `nu8_cli_invite_revoke` |

Rows on the stand (job `p4-stand`, `crates/inimd/tests/e2e_hello.rs`, test
`stand_wp5c`, on WP5b's stand after `stand_wp5b`, fresh profiles; Alice's
`inimd` attached to `srv`, Bob's to `cli`, the same options as NE1 … NE5).
Setup, not a row: both nodes `running`; Alice's invitation (`auto_accept`)
used by Bob, `enrollment.established` on both sides within 600 s, one 1:1
conversation each within 300 s, a text each way delivered once within 300 s
(a failed setup fails both rows).

| Row | Pass criterion | Limit |
|---|---|---|
| NE6 | Bob `lock`s (node `stopped`); Alice sends Bob a text (accepted); 15 s later Bob `unlock`s: his lane gets its first E3, and the text arrives exactly once | the E3 180 s from the unlock's answer; the text 60 s from the E3 (before it counts too) |
| NE7 | 10 s after NE6, Bob's `inimd` stops (`shutdown`, exit 0); Alice sends Bob a text; 10 s later Bob's `inimd` starts again (key file): its node `running` within 60 s, Bob sends Alice a text; his lane gets its first E3, and both texts arrive exactly once; then both `inimd` stop (exit 0) and the stand's `srv` and `cli` still accept on their control sockets | the E3 180 s from the start's answer; both texts 60 s from the E3 (before it counts too) |

The E3 is read from `info.node`'s counter `leaseset_verified` (Bob's lane is
his only Destination, and the counters start with the node), polled every
0.5 s.
The test writes `WP5c NE6 …`, `WP5c NE7 …` (PASS or FAIL) with the measured
times and both nodes' `hello` counters (not criteria) into `p4-wp5c.txt`, the two
`inimd` logs into `wp5c/` (`wp5c-logs.tar.gz`); the routers' logs are kept when
it fails (`wp5b-routers.tar.gz`). Evidence: `p4-evidence.sh` **P13**: rows
NE6, NE7 in this order, each PASS; `stand_wp5c ... ok`, `1 passed`, no FAILED;
`wp5c rc=0` (`validation: P1-P13 ok`). `core-evidence.sh` C1 lists the two
NU8 tests.

**Met** in CI run [51124962007](https://github.com/kidulinim/inim/actions/runs/51124962007)
(commit `7c5512d`; results: [p4-results.md](p4-results.md)): the NU8 tests in
job `core`, NE6 and NE7 PASS in job `p4-stand`. No criterion changed after its
first run.

## WP6 — Two routers end to end (`crates/inimd`)

Two patches ([p4-end-to-end.md](p4-end-to-end.md)): **6a** the whole path
through the program on the fork stand, with the E-9 audit over `inimd` and
its router; **6b** the same on the real I2P network, measured.

### Patch 6a — the whole path through `inimd`, each with its own router (job `p4-stand`)

Criteria fixed on 2026-12-25, before the first CI run. No register row closes
with 6a alone: AC-P4-D07 closes with 6b (below).

`crates/inimd/tests/e2e_full.rs`, part `wp6` of `p4-stand.sh` in the job's
part 3, on a fresh stand of its own, started as WP3's in at most two
attempts. Alice's and Bob's `inimd` run their own routers (test-hook build of
the run, test network 77, `--reseed-file` with the stand's bundle), each
under `strace` from its first to its last system call; Carol's and Eve's are
attached to `srv`, Dave's and Frank's to `cli`. Session options as NE1 … NE5.
Alice's takes one contact per lane (`--lane-keys 1`). Key-file profiles.
"Texts" means one each way, each in the other's store exactly once, marked
untrusted. One test, the rows in order; everything is asked over the
program's own socket.

| Row | Pass criterion | Limit |
|---|---|---|
| WE1 | both routers `ready`, both nodes `running`; `info` shows for each a router of its own (`i2pd-inim`, netid 77, reseed `file`, 0 restarts, another pid than the other's) and its node on that router's socket (`supervised`) | 60 s each |
| WE2 | Bob uses Alice's one-time invitation (no auto-accept): she lists his request with the invitation's id, his name marked untrusted, not a link's; she accepts: `established` on both sides, one conversation on each, the same six-digit SAS; texts | request 600 s; established 600 s; conversation 300 s; texts 300 s |
| WE3 | the invitation's key is replaced: the contact row says `bootstrap` false on both sides, Alice counted a finished rotation; texts | 300 s; 300 s |
| WE4 | Carol, Dave and Eve use Alice's public link: three waiting, each with the link's id; none is a contact before Alice's answer. She accepts Carol, refuses Dave, refuses and blocks Eve: with Carol `established`, one conversation, texts; the queue is empty; the blocklist is Eve alone; for at least 60 s after the answers Dave and Eve have no contact and no event about the request, and it is in the same state for both (the blocked cannot tell from the refused) | queue 600 s; established 600 s; 300 s; 300 s |
| WE5 | Frank's npub is blocked before he asks; he uses the link: Alice's node drops his request (`enroll_blocked` +1); 60 s later nothing is listed, there was no event of it, Frank has no contact and his request is still `requested`; the link withdrawn: `revoked` | 600 s |
| WE6 | lanes: Alice's contact row for Bob says lane 1, for Carol lane 2; texts with Bob and with Carol | 300 s each |
| WE7 | SIGKILL to Alice's router: her `inimd` has a new one `ready`, the old pid gone, 1 restart, her node not restarted; texts with Bob and with Carol; the transport asked the new router for its contacts (`lookups` +2 at least; the order is WA5's) | ready 60 s; texts 600 s each |
| WE8 | Alice sends Bob a text and her `inimd` gets SIGKILL as soon as it answered `queued`; the router it left runs on; `inimd` started again stops that router (`leftovers_stopped` 1), has its own `ready` and its node `running`; the text arrives exactly once; texts with Bob and with Carol | ready and running 60 s each; 600 s each |
| WE9 | the power goes: Alice sends Bob a text, and as soon as it is `queued` her `inimd` and her router get SIGKILL together; `inimd` started again finds no router to stop, has its own `ready` and its node `running`; the text arrives exactly once; texts with Bob and with Carol | as WE8 |
| WE10 | Alice revokes Bob: `router_confirmed`, no contact row; a text Bob sends after that is not in Alice's store 60 s later and after Carol's came; texts with Carol | 180 s; 300 s |
| WE11 | two come back, each by a new one-time invitation of Alice. Bob, whom she removed: his program still has her as a contact and refuses the invitation (`already_contact`); he removes her and uses it. Carol, who removed Alice while Alice still has her: the request says so (`again`). Alice accepts both and her `inimd` gets SIGKILL as soon as it answered; started again, each npub names a conversation at both ends, the same and not the former one; texts by npub with both; a text to the id of a former conversation is refused, reason `conversation_closed`, at Alice, Bob and Carol (Phase 5 patch P5.2b) | requests 600 s; conversations 600 s each; texts 300 s each |
| WE12 | all six stop with exit code 0; Alice's and Bob's routers are gone, the ones left by WE8 and WE11 too; no log holds a panic; no node counted a failed step | 40 s each |
| WE13 | nothing said, nobody's name and no key is in a log: every text of the run, the npub of all six (both also in hex), the token of every start of `inimd`, the bodies of the invitations and the link are in none of the logs of the six `inimd`, of Alice's and Bob's routers and of the stand's four (level debug); no log is empty | — |

The audit, after the test, over the traces of Alice's four runs of `inimd` and
Bob's one (`crates/ci/wp6-audit.py`; its rules in the design, §2):

| Row | Pass criterion |
|---|---|
| WA1 | the traces hold exactly the programs the rows started: Alice 4 `inimd` and 5 routers, Bob 1 and 1; no other program, no call of a process not known; every line of every trace accounted for |
| WA2 | `inimd`: 0 violations: no socket of a network family (a refused one counts), no `io_uring`, no Unix socket but its own API and its own router's two, no program started but its router (6 times); and it did talk to its router |
| WA3 | the routers: 0 violations of E-9's rules (links to the stand's routers and the other's, own listener, own sockets, kernel), one TCP listener each; and there were links out and data on them |
| WA4 | every LeaseSet stored at the two floodfills during the run is an Encrypted LeaseSet2 (type 5), at least one at each |
| WA5 | on every I2CP connection of `inimd` to its router, a contact's address was looked up (HostLookup) before the first datagram went out; every run of a router had at least one connection with a datagram; every write was read as a frame. This is what AC-P4-D07 carries from E-7: a contact is resolved after each session is made and before its first send (per contact, before every datagram: TU4) |

Evidence, `p4-evidence.sh` **P17**: `p4-wp6.txt` exactly WE1 … WE13, WA1 …
WA5 in this order, each PASS; `stand_wp6 ... ok`, `1 passed`, no FAILED; the
audit's selftest passed (its faults each found by their row and by no other)
and no violation shown; its stand started in one or two attempts; `wp6 rc=0`,
`wp6_audit rc=0`, `wp6_leftover_routers 0` (`validation: P1-P17 ok`).

Read before the first run by the second expert (2026-12-25), who asked for
WE9, WE11, WE13 and for the order in WE7, now WA5. The part runs alone with
`P4_PARTS="wp6"`; P5.6 runs it for AC-T-11 and AC-MVP-07.

`--lane-keys` (job `core`): NU1's refused sets get four more: `--lane-keys`
without a router, without `--test-net`, 0 and 79.

### Patch 6b — the real I2P network, measured (workflow `real-net`)

Not a part of `build-core`, and no patch is judged by it. The steps RN1 …
RN12 are described in [p4-end-to-end.md](p4-end-to-end.md) §4; a step that did
not work is a result. A run counts when it came to its end and its record
holds no address and no router's name.

**Met** in CI runs [51731325096](https://github.com/kidulinim/inim/actions/runs/51731325096)
(`build-core`: C1 … C9, 433 tests, P1 … P17 ok, every stand at its first
attempt) and [51731325288](https://github.com/kidulinim/inim/actions/runs/51731325288)
(`real-net`: RN1, RN2, RN6, RN12 ok) on `99a5009`; no criterion changed after
its first CI run.

**AC-P4-D07** closes with 6a's rows and one run of `real-net` in which

| Step | Must hold |
|---|---|
| RN1 | both `inimd`, each with its own router reseeded from the I2P network, have a LeaseSet their router verified |
| RN2 | an invitation led to a contact and one conversation on both sides |
| RN6 | ten texts each way: none lost, none twice |
| RN12 | all stop with exit code 0, no failed step |

## F-14 — A hidden router under `inimd` (part `hidden` of `p4-stand.sh`)

Criteria fixed on 2026-12-25, before the first CI run, read by the second expert;
they and the fork's own (HR1 … HR11, stand mode `hr1`) are in
[f14-hidden-router.md](f14-hidden-router.md) §8. `crates/inimd/tests/e2e_hidden.rs` on
the network of `i2pd-fork/scripts/hr1-stand.py net` (3 floodfills, 8 relays, two and
four of them stock i2pd 2.61.0 and 3.0.0.1; netid 79; tunnels of two hops).

| Row | |
|---|---|
| HD1 | Alice's router is an ordinary one, Bob's is hidden: met by an invitation, texts both ways and one of 20 000 characters, before and after his restart; nobody but his neighbours learned of him |
| HD2 | his connections end, his network is gone for five minutes |
| HD3 | first peers he cannot use: `info` says why |
| HD4 | he goes to the office, home, to the office and home again, his router with a new identity each time and never stopped; at home he only listens, the second time after a silence ([network-changed.md](network-changed.md), fork patch `0035`) |
| HD5 | six of his neighbours, one after another, take his new connection and nothing comes back from them ([silent-path.md](silent-path.md), fork patch `0037`) |

Evidence, `p4-evidence.sh` **P18**: `p4-hidden.txt` exactly HD1 … HD5, each PASS;
`stand_hidden ... ok`, `1 passed`, no FAILED; `hidden rc=0` (`validation: P1-P18 ok`).

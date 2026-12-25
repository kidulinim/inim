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

## WP3 — Transport with lanes (`crates/inim-transport`)

### Patch 0 — the interface types

**Status:** COMPLETE — criteria met in the CI run of record
[50238780248](https://github.com/kidulinim/inim/actions/runs/50238780248)
(commit `7b595d8`, tree `5d941ef9…`, workflow `build-core`: `msrv`, `core`,
`p4-stand` all success). It closes no register row.

| Row | Run of record |
|---|---|
| T1 … T5 | the six tests `ok` in `core/…/test.log` (C1 found all six names); 194 tests passed (188 before + 6), 0 failed, the same 6 ignored as in run 50192144451 |
| msrv | `steps: msrv=success` in `core/…/result.txt`: on this commit the job builds `inim-transport-api` and `inim-i2cp --no-default-features --all-targets` under `set -o pipefail`; its log is the run's artifact `msrv-log` (3.08 KB), which is not copied to `ci-evidence` |
| p4-stand | `validation: P1-P6 ok`, stand at the first attempt (unchanged by this patch) |

Evidence: `runs/7b595d85f466c5531f63ddc3930d7e1d90b64324/core/50238780248-1/`
and `…/p4/50238780248-1/`. The coder's report matches the record. L2's
message to the coder asked for `msrv.log` from `ci-evidence`, where it has
never been; WP3 patch 1 has the `core` job copy the `msrv-log` artifact into
the evidence, so that the MSRV log is part of the record too.

Local run before the CI run (2 cores, toolchain 1.97.1 and the MSRV 1.90):
`inim-i2cp` 27 unit tests (T1 new) and its two vector tests; `inim-transport-api` 5 tests
(T2 … T5); `inim-els` and `inim-wire` unchanged and passing; clippy
`-D warnings` and fmt clean; `inim-i2cp --no-default-features --all-targets`
builds and lints (no tokio), `inim-transport-api` has no tokio in its tree.

Mutations (source restored after each): M1 three padding blocks in the
signing area → two (killed by T1 and `layout`); M2 `compact()` skipping the
signing area's blocks (T1); M3 A3 delaying sends (T4); M4 `same_as`
ignoring the number of LeaseSet keys (T3 — survived the first version of
T3, which then got the assertion "one more LeaseSet key is other keys");
M5 `Debug` of A5 printing the key (T5); M6 F-4 on for enrollment and link
Destinations (T4).

Found by the WP4 author's review (2026-12-18, before the first run): `Debug`
of A5 printed the remote's b32, and `RemoteRef`'s derived `Debug` its keys;
logged remotes add up to a contact list (spec §4 "Logging", ADR-025
decision 5). Now A5 prints only `id` and `RemoteRef` only its number of
statics; T5 checks that the own Destination's address is printed and a
remote's is not. His test looked only for the b32 and a hex hash; the
derived `Debug` prints keys as a list of numbers, so it gained checks of the
remote's key bytes in three forms. Mutations: M7 `RemoteRef` back to the
derived `Debug`; M8 A5 printing the remote's b32; M9 `RemoteRef` printing
its hash as `{:02x?}`; M10 printing its padding; M11 printing its signing
key in hex; M12 A1 without the own address — all killed by T5. The
review's version of the test killed only M8.

### Patch 1a — fork patch 0022 (remote keys pinned, `outbound_refused`)

**Status:** complete 2026-12-19. CI runs of record on `55f4e40`:
`build-i2pd-fork` [50369181117](https://github.com/kidulinim/inim/actions/runs/50369181117)
and `build-core` [50369186993](https://github.com/kidulinim/inim/actions/runs/50369186993).
Closes no register row by itself (it serves AC-T-08 in patch 1b).

CI, verified from `ci-evidence` (`runs/55f4e40…/`):

- `build-i2pd-fork`: `build` V1–V6 ok, the series `0001`–`0022` applied
  (22/22); `test-outbound-pinned` Q1 … Q9 and `test-outbound-pinned: all
  checks passed` in both images (regular and `-DINIM_TEST_HOOKS`); every
  other unit test as before. The five `e1` parts `overall: success`, V1–V8
  ok (part 3 passed `e3` on its retry, as runs before it did).
- Job `e1/part4` was red in attempt 1 although its result was `success`
  and its evidence commit `cd3272a` is on `ci-evidence`: the first push
  went through, the client lost the answer ("HTTP/2 stream was not closed
  cleanly"), and each retry, a new commit, was refused by the other parts'
  pushes, so the script reported "NOT published after 6 attempts". The job
  alone was run again (attempt 2, `runs/55f4e40…/e1/50369181117-2/`):
  `overall: success`, V1–V8 ok, no case passed on a retry, one evidence
  commit (`6fb8b08`); attempt 2 is of record. Patch 1b fixed the
  publishing in the three evidence scripts.
- `build-core` on the same commit: `core` C1–C9 ok (203 tests);
  `p4-stand` P1–P6 ok, its router built from the whole series, so with
  0022 (the option off in every existing row): the baseline for patch 1b.

No criterion changed after its first run.

Why: ADR-025 amendment item 2. Over I2CP a refused send is `MessageStatus`
5, as is a send without an outbound tunnel or a live lease; on an
enrollment or link Destination (F-4 off) nothing checked the key a remote's
LeaseSet carried, and F-5 `session_up` names no remote and comes only with
the remote's reply. Now the router pins each remote to the static keys the
core gave with its credential and says which key of which remote it
refused.

Local run (2 cores, gcc 13.3, series `0001`–`0022` applied with `git am` on
`635b013a`, 22/22, the result byte-equal to the development tree): regular
build and `-DINIM_TEST_HOOKS` build, each from clean; in both
`test-outbound-pinned` Q1 … Q9 pass, and `test-allowlist-outbound`,
`test-events`, `test-control`, `test-allowlist` (both builds),
`test-keyring-revocation`, `test-i2cp-session-options` (regular) still pass.
New compiler warnings: none (the one in `InimControl.cpp`'s router event
lookup predates 0022). An incremental build after a header change
recompiled only three files (the tree had no dependency files): every
build above is from clean.

Mutations (each alone, libraries rebuilt, test rerun): M1 no pin check in
`GetRoutingSession` (killed at Q4); M2 pinning without the option (Q2); M3
no key-ring entry allowed (Q5); M4 the entry looked up by the identity
hash instead of the key-ring id (Q3); M5 no event for 0021's refusal (Q7);
M6 the event without the refused key (Q4); M7 `outbound_refused` not a
subscribable name (Q9); M8 the default subscription without the new bit
(Q9); M9 routers pinned (Q8); M10 pin refusals counted as F-4 refusals (Q4).
All killed.

### Patch 1b — `inim-transport` on the stand

**Status:** complete 2026-12-19. CI run of record
[50471295504](https://github.com/kidulinim/inim/actions/runs/50471295504) on `c9cea70`. Closes **AC-T-08**.

CI run of record, verified from `ci-evidence`
(`runs/c9cea70…/core/50471295504-1/`, `…/p4/50471295504-1/`); the tree of
`c9cea70` is the one delivered:

- `msrv` success; `msrv.log` recorded (three builds on Rust 1.90, the
  third `inim-transport --lib`).
- `core` C1–C9 ok, 218 tests (203 + 15): the fifteen unit tests of
  `inim-transport` (TU1 … TU13) ok.
- `p4-stand` P1–P7 ok, both stands at the first attempt; WP1, `els_live`
  and the four `els*` modes rc 0. WP3 (`stand_wp3` 1 passed, 562 s; `wp3
  rc=0`):

| Row | Result |
|---|---|
| TS1 | Alice–Bob established in 40.7 s, Alice–Carol in 32.9 s |
| TS2 | delivered once both ways: 0.09 s and 0.08 s |
| TS3 | the stranger resolved Alice's lane and sent 3 Datagram2s: none reached her node; `not_allowlisted` 0 → 3; router allowlist 2 keys = node allowlist 2 |
| TS4 | `srv` SIGTERM: E5 down, up after 21.7 s; delivery 2.8 s |
| TS5 | `cli` SIGKILL: E5 down and up; delivery 184 s |
| TS6 | Alice's core restarted: E5 up; delivery 94 s |
| TS7 | AC-T-08: Carol's card at Alice names another key: one E6, the node's `PeerKeyMismatch`, 4 `outbound_refused`, nothing at Carol |
| TS8 | 0 identity-hash lookups at the floodfills (4 Destinations), 37 b33 lookups |
| TS9 | no E8, no E2, no E6 outside TS7 |
| TS10 | every Destination up got E3 (E1 40, E3 18, E4 13, E5 16, E6 1, E7 8, E9 4) |

`wp3-stand-ctl.log` holds the four calls of `e1-stand.sh` (`halt srv
term`, `relaunch srv`, `halt cli kill`, `relaunch cli`); `p4-wp3-test.log`
the line `test stand_wp3 ... ok`. The coder's report matches the record.
The first run, 50457693488, is kept below (not of record).

What is verified, and what is not yet: AC-T-08 at product level (the node,
its transport, the fork with 0022 on loopback routers). AC-T-06, AC-T-10,
AC-T-11 and D05 are shown in part (rows TS2, TS3, TS4 … TS6) and close
with patch 1c (revocation, over WP4 patch B2), WP4 patch C and Phase 5.

Patch 1b also fixes the publishing of the evidence (found in patch 1a's
run 50369181117, job `e1/part4`) in all three evidence scripts: each
attempt first looks for its own commit; HTTP/1.1; 8 attempts with jitter.
Checked locally with a push that reaches the server and fails at the
client: one evidence commit, the second attempt stops ("already on
ci-evidence").

`crates/inim-transport`: one task per local Destination with its own I2CP
and control-channel connection; the logic is a sans-IO core (actions,
router messages, control answers and events, ticks in; bytes and events
out). ADR-025 amendment of 2026-12-19 records what was built.

Unit tests (job `core`): 15 (TU1 … TU13), all pass; clippy `-D warnings`,
fmt clean; `inim-transport`'s library builds on Rust 1.90.

Mutations of the core (each alone, the unit tests rerun): TM1 E2 after the
lookup (killed by TU4); TM2 a send not held by an A4 or A5 in flight (TU3,
TU13); TM3 no `keyring.set` on reconnection (TU9); TM4 the applied
allowlist not in the new session's options (TU9); TM5 E3 for a lower
version (TU6); TM6 no second hand-over of a refused LeaseSet (TU7); TM7 E6
not deduplicated (TU5); TM8 lookup by hash instead of b33 (TU3, TU4,
TU10); TM9 A6 for an unknown remote reported as existing (TU10); TM10 E5
up before a LeaseSet was taken (TU2, TU9); TM11 no republish after
midnight (TU12); TM12 small-order keys taken (TU1); TM13 A3 of the same
version taken again (TU6 — survived its first version, which tested only a
lower version; the check of the same version was added, with the clock
moved past the second so that a hand-over would not merely wait); TM14 no
E2 when the allowlist changed during the lookup (TU4 — the first TM14,
"no credential check after the lookup", survived: that branch could not
be reached, because A6 already drops what waits for its remote; the
branch was removed and the allowlist case got its test); TM15 a
Datagram2 signed over the own hash (TU4). All killed.

Stand, local run 1 (2 cores, hook build of `0001`–`0022`, its own stand;
943 s):

| Row | Result |
|---|---|
| TS1 | Alice–Bob established in 249 s, Alice–Carol in 48 s |
| TS2 | delivered once both ways: Alice–Bob 96 s, Alice–Carol 50 s |
| TS3 | the stranger resolved Alice's lane and sent 3 Datagram2s: none reached her node; `not_allowlisted` 0 → 3; router allowlist 2 keys = node allowlist 2 |
| TS4 | `srv` SIGTERM: E5 down, up after 17.4 s; delivery 3.6 s |
| TS5 | `cli` SIGKILL: E5 down and up; delivery 143 s |
| TS6 | Alice's core restarted: E5 up; delivery 175 s |
| TS7 | Carol with a LeaseSet key her card does not name: one E6 at Alice, the node event, 3 `outbound_refused`, nothing at Carol |
| TS8 | 0 identity-hash lookups at the floodfills (4 Destinations), 62 b33 lookups |
| TS9 | no E8, no E2, no E6 outside TS7 |
| TS10 | every Destination up got E3 (E1 58, E3 16, E4 13, E5 16, E6 1, E7 13, E9 4) |

Found in run 1, both written into the criteria before the first CI run:

1. **Delivery after a restart waits for the other side's ratchet
   session** (TS5 143 s, TS6 175 s; TS4, where the other side's router kept
   running and only `srv` restarted, 3.6 s). The restarted Destination keeps
   its static key (the core holds it), so the other side's router keeps
   using its old session, whose tags nobody can read any more, until i2pd
   lets it restart the session (120 s; E-7 finding 1). The frame layer's
   next attempt then delivers (3, 6, 12, 24, 48, 96, 192 s: cumulative 189 s
   for the sixth). Not a transport fault; the limits after a restart are
   420 s (the seventh attempt, 381 s). Phase 5 may shorten it (for example a
   new session announced by the restarted side).
2. **The first enrollment waited for the frame layer**: Bob used Alice's
   invitation before her new enrollment Destination's LeaseSet was
   published; his first lookups failed, and the retries had grown (249 s;
   the second enrollment, to a Destination already up, 48 s). TS1 now hands
   the invitation over once the enrollment Destination reported E3 for the
   client list that holds it.

Local run 2: the whole `p4-stand.sh` as CI runs it (fresh stands for WP1,
the four WP2 modes and WP3; 2 cores): WP1 rc 0 (58 s), `els_live` rc 0,
`els1` `els2` `elsdeny` `elsrevoke` rc 0, WP3 stand started at the first
attempt; TS1 (46 s, 34 s with the E3 wait), TS2 … TS6, TS8 … TS10 PASS
(deliveries after restarts 3.3 s, 181 s, 26.8 s), **TS7 FAIL** (no E6, no
`outbound_refused`). `p4-evidence.sh` on that output (without pushing): P1,
P2, P3, P5, P6 ok; P4 needs the router build log of CI; P7 failed on TS7,
as it should.

3. **A cached LeaseSet hides a remote's new key until it expires** (run 2,
   TS7 as first written: Carol restarted with a LeaseSet key her card does
   not name). Alice's router still held Carol's older LeaseSet, with the
   card's key: the b33 lookup is answered from that cache, the send goes to
   the dead tunnels of Carol's old session, and nothing shows a mismatch
   until the cached LeaseSet expires (up to its leases' 10 minutes) and the
   new one is fetched. In run 1 the row passed by timing. So a contact that
   starts publishing another key is noticed within one LeaseSet lifetime,
   not at once; what AC-T-08 requires holds: the key Alice's router sends
   to is always one of the card's. TS7 now makes the mismatch on Alice's
   side: her core starts again holding a card of Carol that names another
   key (her A5 and her lane's A4 carry it), so the first LeaseSet of Carol
   her router reads does not match — deterministic, and the same condition
   ("the contact's LeaseSet key is not in the `ecies_static_pub[]` the core
   holds").

Local run 3 (WP3 on a fresh stand, the test as fixed for the first CI
run; 624 s): TS1 … TS10 PASS — TS1 44 s and 32 s; TS2 0.07 s and 0.10 s;
TS3 3 datagrams, none at the node, `not_allowlisted` 0 → 3; TS4 up after
12.3 s, delivery 3.4 s; TS5 delivery 178 s; TS6 delivery 204 s; TS7 one E6,
the node event, 3 `outbound_refused`, nothing at Carol; TS8 0
identity-hash lookups, 41 b33 lookups; TS9 clean; TS10 every Destination
up got E3.

First CI run, [50457693488](https://github.com/kidulinim/inim/actions/runs/50457693488)
on `6922db2` (not of record), verified from `ci-evidence`: `msrv` success
(its log now recorded: the third build, `inim-transport --lib` on 1.90);
`core` C1–C9 ok, 218 tests (203 + 15); `p4-stand` P1–P6 ok and every WP3
row passed — TS1 44 s and 33 s; TS2 0.06 s and 0.05 s; TS3 3 datagrams,
none at the node, `not_allowlisted` 0 → 3; TS4 up after 26.9 s, delivery
2.8 s; TS5 delivery 343 s; TS6 delivery 35 s; TS7 one E6, the node event,
3 `outbound_refused`, nothing at Carol; TS8 0 identity-hash lookups, 38
b33 lookups; TS9 clean; TS10 every Destination up got E3; `stand_wp3` 1
passed (648 s), `wp3 rc=0` — yet `overall: invalid`, `validation:
P7:stand_wp3`. The test ran `e1-stand.sh halt` / `relaunch` with the
test's own output, so the script's lines came between libtest's `test
stand_wp3 ...` and its `ok`, and P7's check `^test stand_wp3 \.\.\. ok$`
found no such line. Locally the same happened; only the rows were read
there, not `p4-evidence.sh`. The step "Record evidence" of `p4-stand` is
red by design when the result is not `success`; its evidence commit
(`57e03b9`) is the only one for that job.

Fix: the test writes the script's output to `wp3-stand-ctl.log` (a file,
not a pipe: a router the script starts in the background cannot hold the
test up), copied to `ci-evidence`; P7 and every criterion unchanged.

TS5 in CI took 343 s (limit 420 s; locally 143–181 s): the same wait for
the other side's ratchet session (finding 1), longer on the runner. The
frame layer's seventh attempt (381 s) is the last inside the limit; a
delivery that needs the eighth fails the row. Watched in the run of
record, not changed now; there it took 184 s.

Local run 4 (WP3 on a fresh stand, the fixed test, the same command as
`p4-stand.sh`; 491 s): TS1 … TS10 PASS (TS1 55 s and 34 s, TS4 up after
22.1 s, delivery 7.8 s, TS5 160 s, TS6 53 s, TS7 one E6, TS8 0
identity-hash lookups, 34 b33 lookups); `p4-wp3-test.log` holds `test
stand_wp3 ... ok` on one line, `wp3-stand-ctl.log` the four calls of the
script; P7's checks, exactly as `p4-evidence.sh` has them, ok on this
output (on run 50457693488's log they fail, as they did).

### Patch 1c — revocation on the stand

**Status:** complete 2026-12-20. CI run of record
[50507866518](https://github.com/kidulinim/inim/actions/runs/50507866518) on `532d722`. Closes **AC-T-06**, **AC-T-07**,
**AC-T-09**, **AC-P4-D05**.

CI run of record, verified from `ci-evidence`
(`runs/532d722…/core/50507866518-1/`, `…/p4/50507866518-1/`); the tree of
`532d722` is the one delivered: `msrv` success; `core` C1–C9 ok, 224
tests; `p4-stand` P1–P8 ok, both stands at the first attempt, WP1,
`els_live` and the four `els*` modes rc 0; `stand_wp3` 1 passed (1 073 s),
`wp3 rc=0`, `test stand_wp3 ... ok` on one line, the four calls of
`e1-stand.sh` in `wp3-stand-ctl.log`. TS1 … TS10 PASS as in patch 1b (TS5
and TS6 delivery 172 s each, limit 420 s). The revocation rows:

| Row | Result |
|---|---|
| TS11 | E5 up; Alice–Bob 181 s (Bob's side waited for its ratchet session, finding 1; limit 420 s), Alice–Carol 3.2 s |
| TS12 | talk 40 s; the node handed `[A4, A6, A3]` for Alice's lane, A6 for Bob's lane; Bob's statics and client key gone, Carol's kept, one key fewer; E4 28 ms, E9 29 ms (`existed`), E3 6.0 s after the call; `sessions_closed` 1 (node 1), `ecies_sessions` 2 → 1, one E7 `Revoked` for Bob's static; the router's `allowlist.keys` 2 → 1 = the node's; `Pending`, `Applied`, `RouterConfirmed`, confirmed 6.0 s after the call (after E3) |
| TS13 | Alice's send refused (`AccessRevoked`), no A7 to Bob's lane; the injected A7 refused (E8 `UnknownRemote`); Bob's message: for 179 s no E1 from Bob's lane at Alice, not in her node; `not_allowlisted` 0 → 0 |
| TS14 | tunnels after 8 s; Bob's credential: three lookups, each HostReply 1; Carol's: resolved at the first |
| TS15 | Alice–Carol 0.09 s; no A6 for Carol's lane, no E7 for her static; her statics and client key kept |
| TS16 | E5 up; no A5 or A6 for Bob's lane, the lane's A4 and A3 without him; the router's allowlist 1 = the node's; still `RouterConfirmed`; Alice–Carol 3.3 s |
| TS17 | the only E8 TS13's (Alice, A7 `UnknownRemote`); no E2, no E6; every Destination up got E3 |

The coder's report matches the record. No criterion changed after its
first run.

`stand_wp3` continues after TS10 with TS11 … TS17 (criteria in
[p4-test-matrix.md](p4-test-matrix.md), WP3 patch 1c): Alice's core starts
again with Carol's real card, then Alice revokes Bob with WP4 patch B2's
`Node::revoke_contact`. The test records every action it hands each
transport (kind, Destination, version, remote, keys) and reads Alice's
router through the control channel (`status`: `ecies_sessions`,
`allowlist.keys`, `drops`). TS14 opens a Destination on `cli` that holds
Bob's credential for Alice's lane (three lookups by b33), then replaces it
in that Destination's key ring with Carol's (same lookups): the same
tunnels, so a failed lookup is the credential's, not the Destination's.
No change to the transport or the node: the patch is the test, `P8` in
`p4-evidence.sh`, the CI comments and the documents.

Local run 1 (full `stand_wp3`, TS1 … TS17, on a fresh stand with the
command of `p4-stand.sh`, router built from the series with `0022` and
`-DINIM_TEST_HOOKS`; 1 047 s): every row PASS.

| Row | Result |
|---|---|
| TS11 | E5 up; Alice–Bob 9.1 s, Alice–Carol 0.1 s |
| TS12 | the node handed `[A4, A6, A3]` for Alice's lane, A6 for Bob's lane; Bob's statics and client key gone, Carol's kept, one client key fewer; E4 29 ms, E9 30 ms (`existed`), E3 27.1 s after the call; `sessions_closed` 1 (node 1), the router's `ecies_sessions` 2 → 1, one E7 `Revoked` for Bob's static; the router's `allowlist.keys` 2 → 1 = the node's; `RevocationChanged` `Pending`, `Applied`, `RouterConfirmed`, confirmed 27.1 s after the call (after E3) |
| TS13 | Alice's send refused (`AccessRevoked`), no A7 to Bob's lane; the injected A7 refused (E8 `UnknownRemote`); Bob's message: for 179 s no E1 from Bob's lane at Alice, not in her node; `not_allowlisted` 0 → 0 |
| TS14 | the Destination's tunnels after 12 s; Bob's credential: three lookups, each HostReply 1; Carol's: resolved at the first lookup |
| TS15 | Alice–Carol 0.1 s; no A6 for Carol's lane, no E7 for her static; her statics and client key in TS12's A4 and A3 |
| TS16 | E5 up; no A5 or A6 for Bob's lane, the lane's A4 and A3 without him; the router's allowlist 1 = the node's; still `RouterConfirmed`; Alice–Carol 3.9 s |
| TS17 | the only E8 TS13's (Alice, A7 `UnknownRemote`); no E2, no E6; every Destination up got E3 |

P7 and P8, run as `p4-evidence.sh` has them on this output: ok; on run
50486313452's output (ten rows) they fail (`P7:rows`, `P8:pass-count`), as
they must.

Observed: Bob's router kept its dead session with Alice for the whole
180 s window (`not_allowlisted` did not grow: its messages carried tags
Alice's router had dropped with the session, and no new session was
tried); nothing reached her. In the same run the 1b row TS2 took 192 s for
Alice–Bob (limit 300 s; in CI 0.05–0.09 s): the first message after
enrollment on a loaded two-core machine; not a 1c row, noted.

Mutations (each a local edit on a stand run that went from TS1 straight
to TS11; the source restored after each, not in the patch):

| Mutation | What it breaks | Caught by |
|---|---|---|
| MA | the A3 handed after the revocation still holds Bob's client key | TS12 (`contents=false`), **TS14** (Bob's credential resolved Alice's lane at each of three lookups), TS16 (the key still listed after the restart) |
| MB | the transport answers A4 without `allowlist.remove` at the router | **TS12**: the router's `allowlist.keys` stayed 2, the node's 1 |

MB shows two things the rows rely on. The session count alone would not
have caught it: `keyring.remove` (E9) closed Bob's session too, because
the key ring holds his statics (F-1), so `sessions_closed` was 2 and
`ecies_sessions` fell; the router's key count against the node's
allowlist (TS12 e) is the check that the statics left the router. And TS13
passed under MB: in 180 s Bob's router never tried a new session (its old
one had no answer to wait for), so TS13 shows that nothing of Bob's
arrives, not that the allowlist would drop a new session; that the
allowlist drops one from a key not on it is TS3's (an unknown Destination
on the stand) and E-5's (CI run 49534927143), and TS12 shows Bob's key is
off it.

Amendment of 2026-12-20 (owner decision, recorded in
[p4-test-matrix.md](p4-test-matrix.md) under patch 1c): TS13 counts Bob's
datagrams from 1 s after E4. In local run 1 of patch 2 one datagram of
Bob's reached Alice's transport after E4: Alice's router had decrypted it
just before `allowlist.remove` (`I2CP: F-9: datagram3 from … bound`, then
`allowlist.remove … ok`), it came over the I2CP connection while E4 came
over the control connection, and it never reached her node; Bob's next
message was dropped by the router (`Garlic: Flags/static section AEAD
verification failed`).

### Patch 2 — lanes

**Status:** complete 2026-12-20. CI run of record
[50534702140](https://github.com/kidulinim/inim/actions/runs/50534702140) on `13b8ccf`. Closes **AC-P4-D09** and **AC-T-31**;
with it **WP3 is complete**.

CI run of record, verified from `ci-evidence`
(`runs/13b8ccf…/core/50534702140-1/`, `…/p4/50534702140-1/`); the tree of
`13b8ccf` is the one delivered: `msrv` success; `core` C1–C9 ok, 233 tests
(229 + `remote_in_refusals` + LN1 … LN3; `coordinator_prechecks` ok; the
LN1 … LN3 lines in `p3-report.txt`: Carol's revocation confirmed 6.5 s
after the call, lane 2 closed 60.0 s after the confirmation; LN2 60.5 s;
LN3 the ninth request in a new lane numbered 3); `p4-stand` P1–P9 ok, both
stands at the first attempt; `stand_wp3` 1 passed (1 155 s), `wp3 rc=0`,
TS1 … TS22 PASS, the four calls of `e1-stand.sh` in `wp3-stand-ctl.log`.
The lane rows:

| Row | Result |
|---|---|
| TS18 | E5 up for lane 1; Dave established in 85.5 s; lane 2 opened (A1 Lane 2), up with E3; Dave's card names lane 2 with its LeaseSet key alone; Dave in lane 2, Carol in lane 1; Alice's A5 for Dave's lane on lane 2; lane 2's A4 exactly Dave's statics; no A3 or A4 for lane 1; the router's allowlists lane 1 1, lane 2 1 |
| TS19 | Alice–Carol 2.6 s, Alice–Dave 0.10 s; at Alice Carol's datagrams on lane 1 (2) and Dave's on lane 2 (2), none on a wrong lane; Alice's A7s to Carol on lane 1 (2), to Dave on lane 2 (2) |
| TS20 | lane 2's `[A4, A6, A3]`; its E3 25.0 s after the call; no A3, A4, A5, A6 for lane 1 meanwhile; the router's allowlist lane 2 0, lane 1 1 → 1; `RouterConfirmed`; Alice–Carol 0.12 s |
| TS21 | A2 for lane 2 60.0 s after the confirmation (idle 60 s); the router no longer knows lane 2; not in Alice's database; after Alice's restart: lane 1 up, nothing for lane 2, Alice–Carol 22.6 s |
| TS22 | no E8, no E2, no E6; every Destination up got E3 |

TS13 of patch 1c (amended 2026-12-20) saw one datagram of Bob's at 0 ms
against E4 and none after it: the race the amendment allows for, seen in
CI as well; Alice's router dropped Bob's new session (`not_allowlisted` 0 →
1). The coder's report matches the record. No criterion changed after its
first run.

What it adds (criteria in [p4-test-matrix.md](p4-test-matrix.md), WP3
patch 2; ADR-023 "Implementation"; ADR-025 amendment of 2026-12-20):

- `inim-transport-api`: E8 carries `remote` (`Action::remote`: A5 the
  remote's hash, A6 `remote_hash`, A7 the target), the owner's decision of
  2026-12-20; the transport and the simulated network fill it (TU14). The
  node does not use it yet (WP4 patch D).
- `inim-node`: an emptied extra lane gets a persisted closing time
  (`close_at`, `NodeOptions::lane_idle_s`, 24 h by default) and is closed
  at it with its keys deleted; a busy lane loses its time; a lane is busy
  while a contact, an open imported invitation, an unsettled claim or link
  request, or a revocation short of `router_confirmed` holds it. A new lane
  takes the lowest free number. A request on an auto-accept invitation that
  finds every lane full waits and is told (`EnrollRequest`) instead of an
  error out of the transport event (found while writing LN3: before, the
  error left `on_transport_event` and the stand would have panicked).
- Unit rows LN1 … LN3 (`crates/inim-node/tests/lanes.rs`, job `core`), TU14.
- Stand rows TS18 … TS22: Dave, a fourth profile, in Alice's lane 2 (test
  lane size one key, idle 60 s); `p4-evidence.sh` P9.

Local checks: `cargo fmt` and `clippy --workspace --all-targets -D
warnings` clean; Rust 1.90 builds `inim-transport-api` and
`inim-transport`'s library; `inim-node` lib, `enrollment` (EN1 … EN9),
`links` (LK1 … LK6), `rotation` (RT1 … RT5), `c2_sigkill`, `lanes`
(LN1 … LN3) and `inim-transport` (TU1 … TU14) pass.

Mutations (each a local edit, the source restored after each, not in the
patch):

| Mutation | What it breaks | Caught by |
|---|---|---|
| MU1 | a lane is never closed | LN1 … LN3 (the run never ends: its closing time stays past) |
| MU2 | a new lane is numbered last + 1 again | LN3 (`lanes_full` after lane 3 was retired) |
| MU3 | a revocation short of `router_confirmed` does not keep its lane | LN1, once it set a publication delay of 6.5 s (without it the confirmation came within the second and MU3 survived: the row was strengthened before delivery) |
| MU4 | `lanes_full` of an auto-accepted request leaves the event as an error | LN3 |
| MU5 | the router's refusal of an A5 carries no `remote` | TU14 |
| MU6 | a retired lane's keys go without A2 | LN1 … LN3 |

Local stand runs (full `stand_wp3` on a fresh stand with the command of
`p4-stand.sh`, router from the series with `0022` and
`-DINIM_TEST_HOOKS`, on `71e8264` with C1's node):

- Run 1 (1 149 s): TS18 … TS22 PASS (lane 2 opened, Dave's card naming it;
  both lanes both ways, each datagram on its own lane; Dave's revocation:
  lane 2's A4, A6, A3 only, lane 1 untouched; lane 2 closed 60.6 s after
  the confirmation, gone at the router and in the database, not opened
  after a restart; no E8, E2, E6). TS13 of patch 1c FAILED once: one
  datagram of Bob's seen after E4, decrypted by the router just before
  `allowlist.remove` (see patch 1c above): owner decision of 2026-12-20,
  TS13 counts from 1 s after E4.
- Run 2 (1 124 s, with that change): TS1 … TS22 PASS. TS13: no datagram of
  Bob's after the call, and this time Bob's router tried a new session,
  which Alice's dropped (`not_allowlisted` 0 → 1). TS18: Dave established
  in 48.5 s; TS19: Alice–Carol 94.7 s (after Alice's restart), Alice–Dave
  0.07 s; TS20: lane 2's E3 6.0 s after the call; TS21: A2 60.1 s after
  the confirmation. P7, P8 and P9 as `p4-evidence.sh` has them: ok; on run
  50507866518's output (seventeen rows) they fail (`P7:rows`,
  `P9:pass-count`).

Observed (C1's run of record 50519613258, P1-P8 ok): TS1 took 254 s for
Alice–Bob (limit 420 s; usually 31 – 47 s, 39 s and 44 s in the runs
above on the same code). Not a row of this patch; noted for WP4.


### Patch 3 — fork patches 0023 and 0024

**Status:** **complete** — CI runs of record 51283534343 (`build-i2pd-fork`) and
51283528931 (`build-core`) on `5ce10ac` (end of this section). Implemented
2026-12-22 (L1, first expert). No register row closes with it.

Where it comes from. While D10 was designed, texts on the stand took 91 s and
102 s to arrive after a minute of silence. The side that opens an ECIES
session goes on using it for up to 120 s; its peer forgets it after 15 s if
its reply was not answered, and i2pd never answers one. The second expert's
review of the first prototype found two more: nothing refuses a replayed New
Session, and a revoked peer keeps a session opened at the same time as ours.

Found by this patch's own stand runs: in one of them TS15 took 98 s. The node
answers a `HELLO` with A6 and A5; when the `HELLO` came after the contact's
new session was already established, `keyring.remove` ended that very
session, and the contact went on sending over it until it was 120 s old (both
routers' logs). CI run 51050435965 had shown the same on `0022` (TS15, 90 s).
Item 4 of `0024` and row SY10 are the correction.

What was left out: the prototype also replaced a session in use by the
peer's New Session at once. No router does (i2pd and Java I2P wait 2
minutes, the specification recommends 3), and without the replay check it
made the replay worse (the second expert's measurement: 107 of 120 messages
lost instead of 27). The case it was for, a peer that lost its session, is
the node's: the reset on `HELLO` stays (SY9, SY10, NE6, NE7).

Limits. The list of ephemeral keys is empty after a router restart: a New
Session of the last 5 minutes can then be replayed once. A clock more than 5
minutes behind or 2 minutes ahead of the peer's makes New Sessions fail
(`bad_time` in the log); a router with such a clock has no transport
sessions either.

Local results (2026-12-22, L1; series `0001` … `0024` on the pinned base):

- Unit tests: the fork's tests pass in the regular and in the hooks image,
  among them RP1 … RP7 and SY1 … SY10.
- Stand, hooks image, each block on a stand of its own: SD1 … SD11,
  RD1 … RD9 and NE1 … NE7 PASS. WP3 six times (one with stock i2pd 2.61.0 and
  3.0.0.1 as the floodfills, which are also the tunnels' hops; three with the
  processor kept busy during TS11 … TS13): TS23 PASS in all, 0.04 – 3.6 s a
  text; TS15 at most 0.14 s; every other row PASS but TS17 in one run
  (`E2 1`: the amendment of TS17, TS22 and SD11 in the matrix; the three runs
  after it pass). The two texts of TS23 that took 3.3 s and 3.6 s arrived in
  time over the session, but Alice's router had no live LeaseSet of Carol, so
  F-9 dropped the Datagram3 (`no_leaseset`) and the node's Datagram2 came 3 s
  later, as designed. No router log has a `New Sessions dropped` line: nothing
  genuine was refused.
- Control, the same `stand.rs` on the series `0001` … `0022`: TS1 … TS22
  PASS, **TS23 FAIL**: 0.05 s, 0.05 s and 87 s (Alice's text right after
  Carol's answer).
- The 33 stand modes of job `e1` pass, `e9` (stock floodfills) among them;
  `lsq1` only after its own correction
  ([i2cp-ls-update.md](i2cp-ls-update.md), 2026-12-22): it failed on `0022`
  as well (3 of 4 runs), whenever all tunnels were there before its first
  hold.
- Two destinations in one process, ten messages after a silence: on `0022`
  10 of 10 lost after 20 s and 60 s, 3 of 10 after 100 s, none after 300 s;
  with 0024 none after any of them (SY3).

Mutations, each killed (by the row named):

| Mutation | Killed by |
|---|---|
| the time of a New Session not checked | RP1 |
| its ephemeral key not checked | RP1 |
| age limit 330 s | RP1 |
| ephemeral keys held 100 s | RP2 |
| 600 s ahead allowed | RP3 |
| ephemeral keys never dropped | RP6 |
| the key recorded before the allowlist check | RP7 |
| no response owed to a New Session Reply | SY1 |
| the empty response without a DateTime block | SY1 |
| the response does not end the debt | SY1 |
| an unanswered session kept 15 s | SY2 |
| a revocation ends the session in the table only | SY5 |
| allowlist off: a revocation leaves unanswered sessions | SY6 |
| no allowlist check on messages of a session | SY7 |
| a session removed by key alone | SY8 |
| a reset ends the session at once, as before | SY10 |
| after a reset the session is still sent over | SY10 |
| a session left by a reset never ends | SY10 |
| allowlist off: a removal only detaches | SY5, `test-keyring-revocation` |
| the tags of a detached session dropped at the next cleanup | SY10 |

**Runs of record** (2026-12-23), both on `5ce10ac`, verified by L1 in
`ci-evidence`
(`runs/5ce10ac00821ac6af7898ebf093bb745e1a0419a/`), every job success at the
first attempt:

- [51283534343](https://github.com/kidulinim/inim/actions/runs/51283534343) (`build-i2pd-fork`): `build` with
  `V1` … `V6` ok (`0001` … `0024` applied; the unit tests, RP1 … RP7 and
  SY1 … SY10 among them, in both images); `e1` in five parts, no mode passed
  on a retry; `f10` with `V9`, `V10` ok.
- [51283528931](https://github.com/kidulinim/inim/actions/runs/51283528931) (`build-core`): `msrv`; `core`
  `C1-C9 ok`, 278 tests; `p4-stand` `P1-P13 ok`, every stand started at its
  first attempt.

| Row | CI result (`p4-wp3.txt`) |
|---|---|
| TS15 | Alice to Carol 0.07 s after Bob's revocation |
| TS17, TS22 | no E2, counted or handed before the allowlist changed |
| TS23 | after 135 s of silence 0.05 s; Carol's answer 60 s later 0.05 s; Alice at once after it 0.05 s |

TS1 … TS23 (972 s), SD1 … SD11 (1 124 s), RD1 … RD9 (379 s) and NE1 … NE7
PASS in the same run.

### Patch 4 — fork patch 0025

**Status:** complete 2026-12-23 (L1, first expert). CI runs of record, both
on `398e076` and read from `ci-evidence`:
[51442117169](https://github.com/kidulinim/inim/actions/runs/51442117169)
(`build-i2pd-fork`) and
[51442106032](https://github.com/kidulinim/inim/actions/runs/51442106032)
(`build-core`). `build`: V1 … V6 ok, 25 patches, SY1 … SY13 in both images;
`f10`: V9, V10 ok; `e1`: the 33 modes PASS, `e7` at its second attempt (the
probe, not the router: [e7-results.md](e7-results.md), finding 6); `core`:
C1 … C9 ok, 313 tests; `p4-stand`: P1 … P13 ok, every stand at its first
attempt, TS1 … TS23, SD1 … SD11, RD1 … RD9 and NE1 … NE7 PASS. TS23: 0.05 s
each. No criterion changed after its first run. No register row closes with
it.

Where it comes from. While 0024 was brought to i2pd-hardened, one of 14 runs
of a local network of i2pd routers (stock 2.61.0 and 3.0.0.1 among them) had
no datagram through for two minutes after the start. The server's log said 26
times that a session with the client's key already exists; the client could
read none of its replies. The cause is item 1 of `0024`: it kept a session
whose reply was not answered for 150 s and sent over it all that time. The
peer has tags for 12 replies to one New Session
(`ECIESX25519_NSR_NUM_GENERATED_TAGS`). When the first 12 were lost (tunnels
still being built, a tunnel that fails), it can read none of the later ones,
and until the session is 120 s old its next New Session is taken but not
used. i2pd's 15 s, wrong when the reply had arrived, had limited this case.

The two times are now apart. After 15 s without an answer nothing more is
sent over the session, as in i2pd; but it is detached (`Detach ()`, as the
reset of `0024` item 4), so what the peer sends over it is taken for 180 s,
and the first such message puts it back into use unless another session is
established. The 15 s are checked when a New Session of the peer comes and
when we send, not only at the cleanup every 44 to 74 s.

How much it is, in a simulation outside the tree (300 pairs of destinations
with i2pd's own code, 15 minutes each, a link whose directions fail at random
for 1 to 60 s, the same messages for each version; of the messages that got
through the link, those not taken):

| Version | about 1 message a second | about 1 in 5 seconds |
|---|---|---|
| i2pd 2.61.0 | 2.23 % | 2.45 % |
| `0001` … `0024` | 3.86 % | 0.33 % |
| `0001` … `0025` | 0.29 % | 0.02 % |

What is left is another case: more than 24 messages in a row lost in an
established session, after which the receiver no longer has the tags of the
next ones, until the session is replaced. It is in the protocol; the node's
retries grow apart and do not send so many in a row to a silent peer.

Local results (2026-12-23, L1; the 25 patches applied with `git am` on the
pinned base give the development tree, `f7a2dd01`):

- Unit tests: the 33 tests of the fork pass in the regular and in the hooks
  image, among them SY1 … SY13.
- Stand, hooks image, each block on a stand of its own, each at its first
  attempt: TS1 … TS23, SD1 … SD11, RD1 … RD9 and NE1 … NE7 PASS, with the
  node of `17d126a` and again with that of WP4 patch D10.1. TS15 0.06 and
  0.09 s, TS23 0.04 … 0.05 s; no New Session dropped.
- `e1`: the 33 modes of the five parts PASS, none on a retry.

Mutations, each killed (by the row named):

| Mutation | Killed by |
|---|---|
| the unanswered session sent over for 150 s (`0024`) | SY2 |
| it is still given for sending after 15 s | SY2 |
| the peer's New Session does not replace it | SY11 |
| replaced, it is ended, not detached | SY12 |
| at the cleanup it is ended, not detached | SY2 |
| the peer's message over it does not put it back into use | SY2 |
| put back, it still counts as detached | SY2 |
| put back, its tags still expire | SY2 |
| never answered, its tags never expire | SY2 |
| it replaces an established session | SY12 |
| put back with a key off the allowlist | SY13 |
| no `session_up` when it is put back | SY12 |
| no `session_down` for the session it replaces | SY12 |

### Amendment of TS10, TS17, TS22 (owner decision 2026-12-20)

CI run [50551344883](https://github.com/kidulinim/inim/actions/runs/50551344883)
of patch C2 (commit `58fceaa`): job `core` success; job `p4-stand`
`invalid`, every row PASS except TS17: `E8 [("alice", 1, A7,
UnknownRemote)]` (TS13's injected A7, as required); `Destinations up
without E3: ["alice 2"]`.

From `wp3-routers.tar.gz` (`srv`, Alice's router): `alice 2`, Alice's
enrollment Destination (store hash `xprloko2xq…`), last had an invitation
close at 23:33:02, so the node closes it at 23:43:02 (`ENROLL_CLOSE_S`,
600 s). TS11 restarted Alice's core at 23:42:31 (sessions destroyed, new
ones 2 s later); the node opened the enrollment Destination again (session
16360, 23:42:33), its LeaseSet was accepted at 23:42:59, and the node
closed it by its time at 23:43:02 (`Session 16360 destroyed`) — before the
verification, which follows an acceptance by about 6 s (23:42:09 → 23:42:15
for the same Destination before TS11). In patch 2's run the steps before
TS11 took about 40 s longer, the restart fell after 23:43 of that run's
window, and TS17 passed. Not C2: the race exists since patch 1c.

The owner's decision: the three rows do not count a Destination the node
itself closed after its last E5 up ([p4-test-matrix.md](p4-test-matrix.md),
amendment at the end of WP3); such Destinations are printed apart. The rule
is one function in `stand.rs` (`up_without_e3`) with its own test,
`up_without_e3_rule` (job `core`). Locally: that test passes; `stand.rs`
builds; fmt and clippy clean. The run of record for C2 is the first
`p4-stand` run after the amendment.

### LN4 and the shared stand code (2026-12-21)

**Status:** **complete** — CI run of record
[50677619074](https://github.com/kidulinim/inim/actions/runs/50677619074)
on `f280e31` (implemented 2026-12-21 by the first expert, with WP4 patch
D2's stand wiring, WP4 below). Criteria:
[p4-test-matrix.md](p4-test-matrix.md), end of WP3.

Run of record, verified by L2 in `ci-evidence`
(`runs/f280e31ea1417c3e39bfcd4ca0c9550d22512258/{core,p4}/50677619074-1/`):
job `core` success, `C1-C9 ok`, 252 tests (251 + LN4); `p3-report.txt`
`LN4 a lane freed without a revocation closes: … given up (rejected) 7199 s
after it was made, A3 and A4 of lane 2 at the end, lane 2 closed (A2) 60000
ms after the end …`. Job `p4-stand` success, stand in one attempt, `P1-P11
ok`: TS1 … TS22 PASS on the split `stand.rs` (`wp3 rc=0`, 1377 s), TS17
`E8 [("alice", 1, A7, UnknownRemote)]; E2 0; E6 0; Destinations up without
E3: [] (closed by the node before E3: [])` and TS22 printed through
`Contract`; TS12 PASS (`sessions_closed 1`, router `ecies_sessions 2→1`) —
the local failure below was that machine's; `wp4 skipped: no
stand_wp4.rs`, `wp4: no stand_wp4.rs`; RD1 … RD9 PASS, `wp5_leftover_routers
0`.

- **LN4.** After C2b the second expert asked whether other paths free a lane
  without an immediate check (an idle node wakes only at `next_wake`). Read
  path by path (`end_request`, the inviter's answer `consumed` or `expired`,
  a claim that fails, a revocation): each takes keys out of the lane's
  client list and allowlist (A3, A4), and the answer (E3, E4) syncs the
  lanes. A first try on the simulated network confirmed it: Bob's request
  on Carol's used invitation, unanswered and given up after 7199 s (the
  invitation's hour plus `BOOTSTRAP_EXTRA_S`), lane 2 closed exactly 60 s
  later. My earlier answer to the second expert (that such paths wait) was
  wrong; no code change, LN4 keeps the path to it and `sync_lanes` states
  the rule. Locally LN1 … LN4 pass (LN4 7 s).
- **The shared stand code.** `stand.rs` (2008 lines) split into
  `stand_support/mod.rs` (the profile, stand control, options, rows,
  `Mallory`, `up_without_e3`, `Contract`) and `stand.rs` (TS1 … TS22 and the
  rule's test). TS17 and TS22 use `Contract` with the same row text.
  `inim-node` as a dev-dependency of `inim-transport` with `sim`.
- **D2's stand wiring:** the WP4 block of `p4-stand.sh`, `p4-evidence.sh`
  P11 (checked locally on fixtures: no file and skipped; no file, not
  skipped; rows as listed; a row missing; a FAIL row; two `rows:` lines;
  a first version stopped the script under `dash` with `set -e` when the
  file was absent — a final `[ -f … ] && fail` — now an `if`), the job's
  limit 180 min.

Local stand run of the split `stand.rs` (the WP3 block of `p4-stand.sh`
by hand, router series `0001` … `0022` with test hooks, two cores, 1455 s):
21 of 22 rows PASS, TS17 and TS22 with `Contract` print as before
(`closed by the node before E3: []`). TS12 failed: `sessions_closed 0`,
router `ecies_sessions 1→1` — Bob's ratchet session at Alice's router had
ended 20 s before the revocation (`srv`: `59 ECIESx25519 tags expired` at
19:51:00, `allowlist.remove` at 19:51:20); on this machine TS11's and
TS12's talks took 162 s and 153 s (CI: 51 s and under 0.1 s). TS12's code is
not touched by the split; CI decides.

## WP4 — Contact establishment (`crates/inim-node`, `crates/inim-wire`)

Criteria: [p4-test-matrix.md](p4-test-matrix.md) WP4. Where the rows close:
owner decision D10 (2026-12-18, [p4-plan.md](p4-plan.md)).

### Patch A — wire formats frozen

**Status:** COMPLETE — criteria met in the CI run of record 50192144451
(commit `7abaac1`, workflow `build-core`: `msrv`, `core`, `p4-stand` all
success). Closes AC-T-01 at the object level (D10).

What the patch contains: ADR-005 "Wire formats (frozen)" (exact CBOR keys
of every contact object, the text rule, the invitation URI, the SAS);
ADR-025 (core ↔ transport interface, agreed with the WP3 author);
`crates/inim-wire` modules `contact` and `text`; the vectors
`crates/inim-wire/vectors/contact.v1.json` (15 valid objects, 103 refused,
16 validity cases, 15 URI cases, 37 texts, 2 SAS codes, 5 request/response
bindings, 6 Destinations, 4 test accounts); the independent checker
`crates/ci/contact-vectors.py`.

Found while freezing (written into ADR-005):

1. A card or invitation cannot name its Destination by a b33: the b33 holds
   only the signing key, while the Destination hash that F-9 proves for a
   Datagram2 sender (and that step 4 compares) covers all 391 bytes,
   including the identity's X25519 key and a random padding block. They now
   carry the compact form (96 bytes), from which hash, b33 and key-ring id
   follow; the vectors check all three against `inim-i2cp`'s own code and
   an independent Python implementation.
2. The KeyPackage in `ENROLL_REQ` is TLS bytes as in `KP_RESP` (ADR-021 item
   4); "Marmot JSON" was written before ADR-021.
3. A revoked link could not both delete its keys at once and keep its queued
   requests answerable (`ENROLL_RESP` must leave from the Destination that
   received the request, F-4 in both directions): the keys stay, without a
   published LeaseSet, until the last queued request of that link is
   decided or expires.
4. `ENROLL_RESP` names its signer (`n`): a `consumed` or `expired` answer has
   no card to name it.

Found by the WP3 author's review of the first version (2026-12-18, before
any CI run):

5. The decoders took any 32 bytes but zero as an X25519 public key. A key
   with the top bit set or of small order passed `kb`, the offer's and the
   rotation's `k` and the signature check; `inim-els` then refuses to build
   the LeaseSet holding it (`BadKey`), so one such key from a stranger
   accepted through a link, or from any group member through an offer,
   would take a whole lane's LeaseSet down (ADR-025 A3 → E8), and i2pd
   refuses such keys anyway. Now every X25519 public key on the wire, the
   type-4 LeaseSet keys included, must be usable (top bit clear, not of
   small order; Rust checks with an X25519 exchange, Python with libsodium's
   blocklist of seven values).
6. The text rule closed bidi controls but not text a person does not see and
   a language model reads: tag characters ("ASCII smuggling") and chains of
   variation selectors. Both refused now. The WP3 author proposed refusing
   every tag character (the flags of England, Scotland and Wales would turn
   into a black flag); the three recommended subdivision flags are kept as
   whole sequences instead, which leaves no room to hide text and keeps the
   owner's rule that the emoji people type survive.

### Local runs (before the first CI run)

Machine: 2 cores, Rust 1.97.1 (the MDK tag's) and 1.90.0 (MSRV).

| Run | Result | Notes |
|---|---|---|
| 1 | N1 FAIL (fixture) | the test fixture listed a card's features as `test.a`, `test-b_1`; bytewise `-` (0x2D) sorts before `.` (0x2E), so the encoder refused the card as the rule says. Fixture corrected; no criterion changed |
| 2 | N1 … N7 PASS | first version (sent for review): N1 69 decode-stage refusals; N2 11 564 flips; N3 Python `ALL OK n=198`; N7 26 texts |
| 3 | N1 … N7 PASS | after the review (findings 5, 6; rebuilt on `d98814c`, the WP2 close-out): N1: 17 objects round-trip, the seven small-order keys and their top-bit twins unusable, 256 public keys usable, 82 decode-stage refusals; N2: 11 560 decodable single-bit flips all fail verification (four fewer decode now: flips that made a LeaseSet key unusable), 15 signature refusals; N3: 149 vectors in Rust, Python `ALL OK n=222` (19 BIP-340 vectors, 4 accounts, 6 Destinations, 15 valid, 5 bindings, 2 SAS, 15 URIs, 37 texts, 103 refused, 16 validity); N4: 10 accepted, 12 rejected; N5: 200 000 inputs, 25 195 accepted and re-encoded to themselves, no panic; N6: one-time invitation 337 B CBOR / 459 characters, link with a name 347 B / 472; N7: 37 texts, 23 refused |

Also: `cargo clippy --workspace --all-targets --locked -- -D warnings` clean,
`cargo fmt --all -- --check` clean, `cargo +1.90.0 build -p inim-cbor -p
inim-wire --all-targets --locked` (MSRV) clean, the Phase 3 wire rows W1 …
W4 still pass.

### Mutations (source restored after each)

Rust (each killed by the first failing test binary of N1 … N7):

| # | Mutation | Killed by |
|---|---|---|
| M1 | text rule without U+200F | N1 |
| M2 | expiry skew 60 → 61 s | N3 (and N4) |
| M3 | base64url without the unused-bits check | N3 (and N6) |
| M4 | signing digest without the domain | N2 |
| M5 | LeaseSet keys without the order check | N1 |
| M6 | decoder without the unknown-key check | N1 |
| M7 | request verified without its card's signature | N2 |
| M8 | Invitation size checked only after decoding | N1 |
| M9 | a link with auto-accept allowed | N1 |
| M10 | card `created_at` not checked against the clock | N3 (and N4) |
| M11 | X25519 rule without the top-bit check | N1, N3 |
| M12 | X25519 rule without the small-order check (only "not zero") | N1, N3 |
| M13 | `kb` checked only for zero, as in the first version | N1, N3 |
| M14 | tag characters not refused | N1, N3, N7 |
| M15 | chained variation selectors not refused | N1, N3, N7 |
| M16 | a subdivision flag accepted without its cancel tag | N3, N7 |

(M11 … M16 with `--no-fail-fast`: every failing test listed.)

Python checker (it must not pass a wrong rule): a changed card domain (20
failures), the b33 without the client-auth flag (6), U+2029 allowed (2), an
expiry skew of 61 s (5), base64url without the unused-bits check (1),
BIP-340 verification without the even-y check of R (1: published vector
6), BIP-340 signing without the even-y negation of k (6); a vector file
with one changed valid byte and one wrong SAS code (3 failures); without
the small-order blocklist (10), tag characters allowed (6), chained
selectors allowed (3).

### Run of record: CI run 50192144451 (commit `7abaac1`)

Evidence: `ci-evidence` → `runs/7abaac1b…/core/50192144451-1/` and
`runs/7abaac1b…/p4/50192144451-1/`, checked by L3 from that branch. The
commit's tree is the one of patch A version 2 (after the WP3 author's
review), applied on `d98814c`.

| Check | Result |
|---|---|
| `core` | `overall: success`, `validation: C1-C9 ok`, 188 tests passed, 0 failed (180 before: N1 … N7 and `text::tests::rule_boundaries` added); `n1_contact_codec`, `n2_contact_signatures`, `n3_contact_vectors` (the Python checker inside it: the test asserts `ALL OK`), `n4_validity`, `n5_contact_fuzz`, `n6_invitation_uri`, `n7_text_rules` ok; the Phase 3 rows, `v1_fault_campaign` included, ok |
| C8 | `N6 sizes: one-time invitation 337 B CBOR, 459 chars URI; link (with a name) 347 B, 472 chars; 15 URI cases as expected` (the local figures) |
| `msrv` | success (`inim-wire` with `k256` and `x25519-dalek` builds on Rust 1.90) |
| `p4-stand` | `overall: success`, `validation: P1-P6 ok`; stand started at the first attempt; `keyhelper_live`, `stand_wp1` ok (WP1 S1 … S11 PASS again); `els_live` and the four `els*` modes rc 0 (WP2 W6 … W8 again; 16 Rust-built LeaseSets) |
| toolchain | Rust 1.97.1; X6 (OpenMLS interop vectors) `ALL OK n=15` |

The coder's report matches the record line for line.

### Patch B1 — one-time invitations on the simulated network

**Status:** COMPLETE — criteria met in the CI run of record 50348896434
(commit `5411041`, workflow `build-core`: `msrv`, `core`, `p4-stand` all
success). Rows EN1 … EN9 of [p4-test-matrix.md](p4-test-matrix.md); on the
simulated network they close AC-P4-D01, D02, AC-T-02 and AC-T-03 (owner
decision D10, marked so in the register) and pass the simulated part of
AC-T-04, which closes after the stand scenario of patch D.

What the patch contains:

- **The node side of ADR-025** (`crates/inim-node/src/node/dests.rs`):
  local Destinations with every key created and stored by the core (lane 1
  from the first start; further lanes by ADR-023 placement, which counts
  keys as ADR-025 "Capacity of a lane" says; the enrollment Destination);
  their client lists, allowlists and credentials derived from the rows that
  need each entry (a contact, an invitation, a request, an imported
  invitation) and emitted as A1 … A7 with versions persisted per
  Destination; after every start the complete desired state comes first
  (decision 3). `Node::take_actions` replaces `take_datagrams` (a datagram
  is A7 from the lane of its peer); `Node::on_transport_event` takes E1 …
  E9; `on_datagram` names the local Destination and takes a contact's frame
  only at its lane.
- **Migration `0004`** (`crates/inim-core/migrations/0004_contacts.sql`):
  `local_dest`, `peer_lane` (a contact's lane, its card, the client key on my
  list, my credential for its lane), `invite_out`, `invite_claim`,
  `invite_in`.
- **One-time invitations, both sides** (`node/enroll.rs`, ADR-005 steps
  1–9): create (an enrollment Destination opened if none runs), preview,
  use (placement, keys, KeyPackage, request in one transaction), the
  inviter's checks of step 4, acknowledgement, `ask` with accept and
  reject, auto-accept, the accepted response after its lane's E3, the 1:1
  group on its acknowledgement, cleanup, expiry, the requester's timeout,
  the roll-back of an acceptance never acknowledged, the SAS; six
  enrollment crash points. Enrollment frames have their own frame layer,
  keyed by (local Destination, remote Destination), Datagram2 on every
  attempt.
- **The text rule on profiles** (`profile.rs`): the own fields cleaned
  before signing; a received kind 0 with a refused code point ignored
  (`profile_field_text`); a pasted own one cleaned and signed again
  (`profile_reissued`); an empty text absent.
- **The simulated network as the transport** (`sim.rs`): sessions per local
  Destination, versions, published lists, resolution by b33, client
  authorisation, E6 by hash and by LeaseSet key, E2 before sending, the
  receiving lane's F-4, E8, delays for E3 and E5, a crashed node's sessions
  lost; the Phase 3 pairs (hash aliases) keep their path and their random
  draws.

Found (written into ADR-005 "Implementation notes (patch B1)"):

1. **The enrollment Destination must take the `ACK`s of its own
   responses.** ADR-005 said "`ENROLL_REQ` only", which would have dropped
   the invitee's acknowledgement that step 7 waits for. Corrected in
   ADR-005, ADR-025, spec §6.5 and p4-plan §3.
2. **A request after the cleanup reaches nothing.** Step 8 removes `ik`
   from the list when the response is acknowledged; a later user of the
   invitation cannot decrypt the enrollment Destination's LeaseSet, gets no
   answer and ends `rejected` at its bootstrap expiry (the invitation's
   expiry + 1 h). Only a request in the window between acceptance and
   cleanup is answered `consumed`, and one pending at the expiry `expired`.
   The first test versions expected `consumed` after the cleanup (local
   run 1); the tests and EN3, EN4 were written to the protocol before any
   CI run. For the UI: a reused one-time invitation shows "waiting" until
   its expiry + 1 h (the public link of patch B2 keeps its key and answers).
3. **An auto-accept request persisted just before a crash was never
   accepted** (local run 2, EN6 at `EnrollAfterClaimPersisted`): the
   requester's retries were acknowledged as duplicates. Now accepted on
   start.
4. **A request from an existing contact** would have reached the database
   (`peer_lane` primary key) and failed out of `on_datagram`; now dropped
   and counted (`enroll_already_contact`). Found while planning mutations;
   EN5 covers it.
5. **Datagram2 was decided twice** (the enrollment link and its pump), so a
   mutation of one survived (B1-M4); now the link decides alone.
6. **The group found after a crash** by the fallback (the live 1:1 group)
   was marked established before its Welcome was delivered when the owed
   Welcome was not looked at (B1-M6); EN6 now checks that the owed Welcome
   finds it (`welcomed`).
7. **The bootstrap key's expiry is not enforced yet:** without rotation
   (patch C) it would cut every contact one hour after its invitation
   expired. Recorded; patch C enforces it together with rotation.

#### Local runs (before the first CI run)

Machine: 2 cores, Rust 1.97.1.

| Run | Result | Notes |
|---|---|---|
| 1 | EN1, EN2, EN5 PASS; EN3, EN4 FAIL | finding 2: the tests expected `consumed` after the cleanup; rewritten to the protocol (criteria written so before any CI run) |
| 2 | EN6 FAIL at `EnrollAfterClaimPersisted` | finding 3, fixed in the node |
| 3 | EN7 PASS but the LeaseSet-key E6 not exercised | the test now sends after the wrong static and counts two E6; EN5 extended (KeyPackage of another account, existing contact, a response bound to another request) |
| 4 | EN1 … EN9 PASS | after findings 4–6; every Phase 3 test of `inim-node` that ran passed (binding B1 … B7, C2 SIGKILL, V13, V1b 20 seeds; the run stopped at the background limit of the machine during V1's last seed and was repeated in run 5) |
| 5 | full workspace (`cargo test --workspace --locked --no-fail-fast`, as CI) | every test passed but EN4: the existing-contact check (finding 4) stood before the duplicate check, so the accepted requester's own replayed request was counted as a contact's new request. Duplicates are recognised first now (a contact's *new* request still dropped); EN4, EN5 pass, B1-M16 still killed |
| 6 | EN1 … EN9 PASS | on the final code (after run 5's fix); with run 5's other results: every test of the workspace passes — 202 here (CI adds K8's second run: 203), every name of C1 is `ok`, every C8 line written (`EN1` … `EN9`, `N6 sizes`, `V1 20 seeds … finding 10`); V1 (20 seeds, split seeds none) and V1b (20 seeds) pass unchanged |

Also: `cargo clippy --workspace --all-targets --locked -- -D warnings`
clean, `cargo fmt --all -- --check` clean, `cargo +1.90.0 build -p
inim-core --all-targets --locked` (MSRV, the new migration) clean; `git am`
of the patch on a fresh clone of `1ab72e6` gives the same tree.

#### Mutations (source restored after each; each killed by its EN test)

| # | Mutation | Killed by |
|---|---|---|
| B1-M1 | no check that the router-proven sender is the card's lane | EN5 |
| B1-M2 | other pending requests not answered `consumed` at an acceptance | EN5 |
| B1-M3 | the accepted response does not wait for its lane's E3 | EN7 |
| B1-M4 | enrollment frames not Datagram2 on every attempt | EN1 (after finding 5) |
| B1-M5 | a start does not send an unacknowledged request again | EN6 |
| B1-M6 | a group created before a crash not found by its owed Welcome | EN6 (after finding 6) |
| B1-M7 | the lane's allowlist without the enrollment Destination | EN1 |
| B1-M8 | a contact's frame taken on any lane | EN8 |
| B1-M9 | a settled invitation's `ik` kept on the list | EN4 |
| B1-M10 | simulated transport without E2 before sending | EN7 |
| B1-M11 | simulated router: a LeaseSet decrypts with any key | EN4 |
| B1-M12 | simulated router: a crashed node keeps its sessions | EN6 |
| B1-M13 | a pasted profile with a refused code point not signed again | EN9 |
| B1-M14 | a start does not emit the credentials (A5) | EN7 |
| B1-M15 | an auto-accept request persisted before a crash not accepted on start | EN6 |
| B1-M16 | a request from an existing contact not dropped | EN5 |
| B1-M17 | a response not checked against the request it answers | EN5 |

Sizes (EN1): a one-time invitation URI of 459 characters; a request of
989 B and a response of 437 B, one Datagram2 each; established 1.25 s of
virtual time after use with the default one-way delay of 250 ms and
immediate E3.

#### Run of record: CI run 50348896434 (commit `5411041`)

Evidence: `ci-evidence` → `runs/5411041…/core/50348896434-1/` and
`runs/5411041…/p4/50348896434-1/`, checked by L3 from that branch. The
tree of `5411041` is the one of the delivered patch (applied on
`1ab72e6`).

| Check | Result |
|---|---|
| `core` | `overall: success`, `validation: C1-C9 ok`, 203 tests passed (194 before + EN1 … EN9), none failed; `en1` … `en9` ok (`enrollment`: 9 passed, 0 ignored, 138 s); the lines `EN1` … `EN9` in `p3-report.txt` (C8), with the figures of the local runs (EN1: URI 459 characters, request 989 B, response 437 B, established in 1 250 ms of virtual time) |
| Phase 3 | every row passes unchanged: V1 20 seeds, split seeds none (finding 10: withdrawn at the sender 46, delivered to a final member 0); V1b 20 seeds, snapshots equal every time |
| `msrv` | success (`inim-core` with migration `0004` builds on Rust 1.90) |
| `p4-stand` | `overall: success`, `validation: P1-P6 ok`; stand started at the first attempt (WP1 and WP2 rows pass again) |
| toolchain | Rust 1.97.1; X6 (OpenMLS interop vectors) `ALL OK n=15` |

The coder's report matches the record. (Its remark "9 passed; 0 failed;
1 ignored; … 752.85 s" is the line of `faults`, whose `v1_trace` is
ignored by design; `enrollment` has no ignored test.)

### Patch B2 — public link, blocklist and revocation on the simulated network

Implemented 2026-12-19 (L3, second expert): `crates/inim-node`
(`node/links.rs`, `node/revoke.rs`, `db/links.rs`; the request rows of
`node/enroll.rs` shared by one-time claims and link requests), migration
`0005`; rows LK1 … LK6 of [p4-test-matrix.md](p4-test-matrix.md), fixed
before the first CI run. No register row closes (D08 and AC-T-30 on the
stand, owner decision D10; the revocation rows on the stand over WP3, whose
tests drive `Node::revoke_contact`). Verified by the CI run of record
50486313452 (commit `5f7fe45`), below.

Found (written into ADR-005 "Implementation notes (patch B2)"):

1. **One request per owner at a time** also holds across links: a
   requester whose request the owner rejected in silence still waits (14
   days) and cannot use another link of the same owner meanwhile (local
   run 1, LK4 used the same user for two links; the test now uses
   another). Kept: it bounds what one npub puts in front of one owner;
   blocking the owner ends the request at once.
2. **A revocation is `applied` only with E4 and E9:** E3 alone confirms
   nothing (LK6 withholds E9). With the order of §7.9 B the session closes
   at A4, so E4 reports it and E9 reports 0; the typed result adds both.
3. **The owner's own send to a revoked 1:1 peer is refused**
   (`AccessRevoked`, ADR-021 item 8), not sent and dropped: LK3 checks the
   refusal and that no A7 goes to the peer.
4. **A revoked contact enrolled again must be allowed again:** the
   node's refused set (ADR-021 item 8) would otherwise keep refusing it in
   the new 1:1 group; placement in a lane now allows it (LK3, mutation
   B2-M23).
5. **Sessions opened by a send alone** were not counted by LK6 at first
   (mutation B2-M28 survived: messages both ways hid the sender side); LK6
   now sends one datagram with nothing heard back and counts it.
6. **A due timer whose item is not resolved spins the node** (mutations
   B2-M8 and B2-M9: the wake is armed again at the same past instant, the
   test never ends and was stopped). With the code as delivered every due
   item is resolved by the tick that is armed for it; recorded as the
   reason both mutations count as killed.

#### Local runs (before the first CI run)

Machine: 2 cores, Rust 1.97.1.

| Run | Result | Notes |
|---|---|---|
| 1 | EN1 … EN9: EN3 FAIL | its sub-check `link_not_supported` ends with this patch as its text says; `en3` keeps the preview check |
| 2 | LK1, LK2 PASS; LK3 FAIL | finding 3: the owner's send to the revoked peer is refused, the test expected it sent and lost |
| 3 | LK4 FAIL | finding 1; then the expiry instant (the link ends 1 s after its `e`) |
| 4 | LK1 … LK6 PASS | LK1 extended (a contact's request at another link), LK3 (re-enrollment, finding 4), LK6 (E9 withheld, finding 2) |
| 5 | full workspace (`cargo test --workspace --locked --no-fail-fast`, as CI), on `55f4e40` + B2 | every test passed: 208 here (CI adds K8's second run: 209), 6 ignored as before; every name of C1 is `ok` (with `lk1` … `lk6`), every C8 line written (`EN1` … `EN9`, `LK1` … `LK6`, `N6 sizes`, `V1 20 seeds … finding 10`); V1 (20 seeds, split seeds none) and V1b (20 seeds, snapshots equal) pass unchanged; `links` 6 passed in 273 s on this machine |
| 6 | rebuilt on `6fcf2a6` (WP3 patch 1b and its close-out: no change in `inim-node` or in a crate it is built from; `inim-transport`'s stand test drives the node through `take_actions` and `on_transport_event` only): `links`, `enrollment`, `binding`, `c2_sigkill`, `inim-core`, `inim-transport`, `inim-transport-api` | every test passed: `links` 6, `enrollment` 9, `binding` 6, `c2_sigkill` 1 (1 ignored as before), `inim-core`, `inim-transport` (TU tests 15) and `inim-transport-api` all `ok`; clippy, fmt and the MSRV build clean |

Also: `cargo clippy --workspace --all-targets --locked -- -D warnings`
clean, `cargo fmt --all -- --check` clean, `cargo +1.90.0 build -p
inim-core --all-targets --locked` (MSRV, the new migration) clean, each
again on `6fcf2a6`; `git am` of the patch on a fresh clone of `6fcf2a6`
gives the same tree. In CI the count of `core` grows by the six LK tests
(218 → 224).

#### Mutations (source restored after each; each killed by its LK test)

| # | Mutation | Killed by |
|---|---|---|
| B2-M1 | the hourly limit lets the 21st in | LK2 |
| B2-M2 | a full queue does not expire its oldest request | LK2 |
| B2-M3 | an older request replaces a pending one | LK2 |
| B2-M4 | a request older than 14 days taken | LK2 |
| B2-M5 | a request at a revoked link (open to answer) taken | LK4 |
| B2-M6 | a link's keys never deleted | LK4 |
| B2-M7 | a revoked link not opened to answer an accepted request | LK4 |
| B2-M8 | queued requests never expire | LK2 (finding 6) |
| B2-M9 | a link never expires | LK4 (finding 6) |
| B2-M10 | the KeyPackage not validated on acceptance | LK2 |
| B2-M11 | the requester's bootstrap key of a link computed as a one-time invitation's (its expiry, or now, + 1 h), not 14 days | LK1 |
| B2-M12 | the blocklist not checked on arrival | LK3 |
| B2-M13 | the revocation hands out A3 before A4 and A6 | LK3 |
| B2-M14 | sends to a revoked contact not stopped | LK3 |
| B2-M15 | `applied` without E9 | LK6 |
| B2-M16 | A6 of an unanswered revocation not handed out again after a start | LK5 |
| B2-M17 | E4's `sessions_closed` not counted | LK6 |
| B2-M18 | an E8 for a revocation's action ignored | LK6 |
| B2-M19 | a link Destination opened at every start | LK5 |
| B2-M20 | simulated transport: A5 with 17 keys taken | LK6 |
| B2-M21 | simulated transport: A4 closes no session | LK6 |
| B2-M22 | a link's queue change does not reach its Destination (keys kept) | LK4 |
| B2-M23 | a revoked contact enrolled again stays refused | LK3 (finding 4) |
| B2-M24 | blocking does not end my own requests to the blocked npub | LK3 |
| B2-M25 | `revoke_contact` again refused instead of changing nothing | LK6 |
| B2-M26 | a contact's request at a link not dropped | LK1 |
| B2-M27 | a fifth active link allowed | LK4 |
| B2-M28 | simulated transport: a send opens no session on the sender's side | LK6 (after finding 5) |

#### Run of record: CI run 50486313452 (commit `5f7fe45`)

Evidence: `ci-evidence` → `runs/5f7fe45…/core/50486313452-1/` and
`runs/5f7fe45…/p4/50486313452-1/`, checked by L3 from that branch. The
tree of `5f7fe45` is the one of the delivered patch (applied on
`6fcf2a6`).

| Check | Result |
|---|---|
| `core` | `overall: success`, `validation: C1-C9 ok`, 224 tests passed (218 before + LK1 … LK6), none failed, 7 ignored as before; `lk1` … `lk6` ok (`links`: 6 passed, 0 ignored, 155 s), `en1` … `en9` ok (`enrollment`: 9 passed, 244 s); the lines `LK1` … `LK6` and `EN1` … `EN9` in `p3-report.txt` (C8), EN3 with its new text (the link told apart) |
| Phase 3 | every row passes unchanged: V1 20 seeds, split seeds none (finding 10: withdrawn at the sender 59, delivered to a final member 0); V1b 20 seeds, snapshots equal every time |
| `msrv` | success (`inim-core` with migration `0005` builds on Rust 1.90) |
| `p4-stand` | `overall: success`, `validation: P1-P7 ok`; stand started at the first attempt; P7: `stand_wp3` (WP3 patch 1b) drives this node over the real transport, TS1 … TS10 PASS, TS9 `E8 []` |
| toolchain | Rust 1.97.1; X6 (OpenMLS interop vectors) `ALL OK n=15` |

The coder's report matches the record. (Its copy of the line `LK3` ends
at "the link served another use"; the record holds the whole line.)

### Patch C1 — credential rotation on the simulated network

Implemented 2026-12-19 (L3, second expert): `crates/inim-node`
(`node/rotation.rs`, `db/rotate.rs`; hooks in `node.rs`, `node/enroll.rs`,
`node/dests.rs`; `sim.rs`), migration `0006`; rows RT1 … RT5 of
[p4-test-matrix.md](p4-test-matrix.md), fixed before the first CI run, and
the owner's amendment of EN1 and EN7 (2026-12-19). No register row closes
(D04 and AC-T-05 on the stand, owner decision D10).

Found (written into ADR-005 "Implementation notes (patch C1)" where it is
a rule):

1. **The rotation window met EN1 and EN7** (local run 1). With the
   rotation on, EN1 counted one lookup with a key off a list (the
   inviter's `ACK`, sent in the instant between the invitee's E3 of the
   new key and the `Applied` reaching the inviter), and EN7's emptied
   allowlist cut the rotation's `Applied`. The window is ADR-025's design
   (one client-list version, no overlap). Owner decision (2026-12-19, with
   the first expert's four conditions): EN1 checks at `established`, EN7
   begins after the rotation; RT1 … RT5 bound the window and cover an
   interrupted rotation ([p4-test-matrix.md](p4-test-matrix.md) B1,
   amendment).
2. **With a publication delay the enrollment itself looks up too early**
   (local run 3). The invitee sends its request as soon as its lane's A3
   holds `kAB`, before that list is published; the inviter's `ACK` to the
   invitee's lane then fails its lookup until the invitee's E3, and so does
   an invitee that uses an invitation before the enrollment Destination's
   list is published. The frame layer's retries carry it (EN6 and EN7
   pass with 6.5 s; the stand's TS1 passed), so B1's behaviour is kept; on
   the real transport a failed lookup holds the remote off 5 s. RT2 and RT4
   apply the delay from the rotation on. For patch D: the request could
   wait for its lane's E3, as the response does (ADR-005 B1 note 3).
3. **A restarted node's lane cannot be looked up until its list is
   published again** (local run 4): in the simulation the router's
   sessions end with the node, so a send to a restarted lane fails for the
   publication delay whatever the key. RT4 names that gap and judges every
   other lookup strictly.
4. **E8 names no remote** (design): an E8 for the rotation's A3 is matched
   by its version; one for an A5 only by its lane and time (30 s after a
   rotation's A5 there). Enough for a router failure (`Control`) answered
   at once — but not, as the first expert showed after the run, for an A5
   the transport carries out only after reconnecting to a router that was
   down: then the refusal comes later than 30 s, the node takes the holder
   as switched while the router keeps the old key, and the contact breaks
   once the LeaseSet cache expires. Owner decision 2026-12-20: E8 gets
   `remote` (ADR-025 amendment with WP3 patch 2), the node matches by it in
   WP4 patch D (ADR-005 C1 note 5).
5. **The key-in-use check is load-bearing**: without it a `NewKey` with
   another contact's key makes the node's transaction fail on the unique
   `client_key` of `peer_lane` (mutation C1-M6), an error from a peer's
   payload; with it the payload is dropped and counted.
6. **A due timer whose item is not resolved spins the node**, as in B2
   (finding 6): with the expiry disabled (mutation C1-M3) the owner's wake
   stays at a past instant and the test never ends (stopped at 900 s).

#### Local runs (before the first CI run)

Machine: 2 cores, Rust 1.97.1.

| Run | Result | Notes |
|---|---|---|
| 1 | EN1 … EN9 with the rotation: EN1, EN7 FAIL | finding 1; the owner's amendment, then all 9 pass (250 s); LK1 … LK6 pass unchanged (164 s) |
| 2 | RT1, RT3, RT5 PASS; RT2, RT4 FAIL | a lookup of an enrollment Destination before its list was published (finding 2): the tests wait for it |
| 3 | RT2, RT4 FAIL | the inviter's `ACK` to the invitee's lane before the invitee's E3 (finding 2): the delay applied from the rotation on |
| 4 | RT2 PASS; RT4 FAIL | a send to a restarted lane before its list was published again (finding 3): the gap named |
| 5 | RT1 … RT5 PASS | windows: 250 ms without loss (RT1, Carol in RT2, the crash runs, the E8 for A3); 3.3 s (RT2, Applied held), 3.3 s (holder restarted before E3), 10.6 s (holder restarted after E3, Applied held), 3.5 s (E8 for A5); the limits fixed at 2 s and 30 s |
| 6 | full workspace (`cargo test --workspace --locked --no-fail-fast`, as CI), on `937d3a1` + C1 | every test passed: 228 here (CI adds K8's second run: 229), 7 ignored as before; every name of C1 is `ok` (181, with `rt1` … `rt5`), every C8 line written (`RT1` … `RT5`, `EN1` … `EN9`, `LK1` … `LK6`, `N6 sizes`, `V1 20 seeds … finding 10`); V1 (20 seeds, split seeds none) and V1b (20 seeds, snapshots equal) pass unchanged; `rotation` 5 passed in 144 s, `enrollment` 9 in 244 s, `links` 6 in 172 s on this machine |
| 7 | rebuilt on `c360c1b` (WP3 patch 1c and its close-out: `inim-transport`'s stand test, the stand scripts and documents; no change in `inim-node` or in a crate it is built from) | `cargo clippy --workspace --all-targets` clean, so the new `stand.rs` builds against this node (its `NodeEvent` matches are not exhaustive); conflicts only in `PROJECT-STATUS.md` (rows of the dashboard and the register, the journal), resolved by keeping both |

Also: `cargo clippy --workspace --all-targets --locked -- -D warnings`
clean, `cargo fmt --all -- --check` clean, `cargo +1.90.0 build -p
inim-core --all-targets --locked` (MSRV, the new migration) clean;
`git am` of the patch on a fresh clone of `c360c1b` gives the same tree.
In CI the count of `core` grows by the five RT tests (224 → 229).

#### Mutations (source restored after each; each killed by its RT test)

| # | Mutation | Killed by |
|---|---|---|
| C1-M1 | `Applied` sent before E3 of the new key | RT2 |
| C1-M2 | no A5 after `Applied` | RT1 |
| C1-M3 | an unrotated bootstrap key not removed at its expiry | RT3 (finding 6) |
| C1-M4 | no new A3 or A5 after an E8 for the rotation's | RT4 |
| C1-M5 | a rotation payload counted in any group | RT5 |
| C1-M6 | another contact's key taken | RT5 (finding 5) |
| C1-M7 | a `NewKey` that never left not sent again after a start | RT4 |
| C1-M8 | the owner keeps `kAB` (the new key not listed) | RT1 |

#### Run of record: CI run 50519613258 (commit `71e8264`)

Verified from `ci-evidence` (`runs/71e82646974753c95e63f21272449a918c88d886/`);
the commit's tree is the one delivered (`687e7d1`).

- `core` (`core/50519613258-1/result.txt`): `overall: success`, every step
  success (msrv, fmt, clippy, tests, mls_vectors, release),
  `tests_passed: 229` (224 + RT1 … RT5), `validation: C1-C9 ok`; `test.log`:
  229 passed, 0 failed, 7 ignored; `rotation` 5 passed in 139 s,
  `enrollment` 9 in 289 s, `links` 6 in 178 s.
- `p3-report.txt`: the lines `RT1 ` … `RT5 ` as in the local run 5 —
  windows 250 ms without loss (RT1 both, Carol in RT2, the two crashes,
  restart of Bob, E8 for A3), 3 205 ms (RT2, Applied held; 2 lookups off a
  list, both in the windows), 3 751 ms (holder restarted before E3),
  10 441 ms (holder restarted after E3, Applied held), 3 500 ms (E8 for
  A5); every window under its limit (2 s, 30 s). RT3: the end of the window
  at 1 797 711 880 s, 36 lookups off the list, all the holder's after the
  removal. `EN1 … EN9` and `LK1 … LK6` lines unchanged in substance; V1 (20
  seeds, split seeds none, finding 10: withdrawn at the sender 52, delivered
  to a final member 0) and V1b (20 seeds, snapshots equal) pass.
- `msrv` (`msrv.log`): the crates without the engine build on 1.90,
  `inim-core` with migration `0006` included.
- `p4-stand` (`p4/50519613258-1/result.txt`): `overall: success`,
  `stand_start_attempts: 1`, `validation: P1-P8 ok`; `stand_wp3` (WP3's
  TS1 … TS17, driving this node, which now rotates after each enrollment)
  passed in 1 180 s: every TS row PASS, TS9 `E8 []`, TS17 only the injected
  `A7 UnknownRemote`, `Destinations up without E3: []`.
- Observation: TS1 alice-bob took 254 s against 44–47 s in the two runs
  before (alice-carol 33 s as before). TS1 counts from the invitation's
  creation, including the wait for the enrollment Destination's E3 on a
  fresh router, up to `established`; the rotation starts only at
  `established`, so it is not the cause. Stand variance of the same order
  shows in TS5 and TS11; to watch in patch D.

The coder's report matches the record. No criterion changed after the
first run.

### Patch C2 — Destination migration and transport offers on the simulated network

Implemented 2026-12-20 (L3, second expert): `crates/inim-node`
(`node/card.rs`, `node/offer.rs`, `db/offer.rs`; hooks in `node.rs`,
`node/dests.rs`, `node/enroll.rs`, `node/rotation.rs`, `node/revoke.rs`;
`sim.rs`), migration `0007`; rows CU1 … CU5 and OF1 … OF6 of
[p4-test-matrix.md](p4-test-matrix.md), fixed before the first CI run. No
register row closes (D06 on the stand, owner decision D10; AC-T-10 with a
lane migrated on the stand, patch D).

Found (written into ADR-005 "Implementation notes (patch C2)" where it is
a rule):

1. **The migration path met Phase 3 row B3** (local run 1). With every
   unknown sender's `EVENT` handed to the engine, B3 failed: a stranger's
   replay of a peer's frame reached the engine, where B3 (complete since
   Phase 3) requires it dropped before parsing. §6.5's path is needed only
   where the router admits a sender by a contact's static key (F-4, which
   the new Destination keeps); so it holds only at a lane with a contact
   placed in it, and at every other lane an unknown Destination is dropped
   before parsing, as before. B3 passes unchanged; CU2 checks both sides
   (C2-M3).
2. **An offer cannot arrive without a relay** (before the code): its sender
   cannot reach its target, by definition. Patch C2 implements of §6.6
   step 2 only the relay of an offer to its target. The engine's message
   id of a projected message is not the frame's transport id (checked by
   printing both, and the stored record's id matches neither), so the
   relaying member finds the offer's frame by its direct sender: it sends
   the target every recent `EVENT` the offer's sender sent it, each once;
   the target's engine drops what it holds (C2-M9).
3. **Two migrations in one second gave equal card times** (local run 2,
   CU5): the receiver's strictly-newer rule dropped the second card, and the
   contact stayed on the first new Destination. The new Destination's
   cards are now dated now + 1 s and past the lane's previous migration
   (C2-M13).
4. **An offer made inside a pump armed no resend** (local run 2, OF6): an
   offer sent from the group scan (after a join, or a policy changed from
   `never`) left the node without a wake, so an unanswered offer was never
   sent again; OF2 had passed only because other timers refreshed the
   wake. Making an offer now refreshes it (C2-M14).
5. **A non-contact's `card.update` never reaches a node** in the simulated
   network (local run 2, CU3): nothing but an offer is relayed, so the
   `card_update_not_contact` case uses a Phase 3 pair, as RT5 did.
6. **A refusal is one-sided by design** (OF2): there is no refusal message,
   so the side that accepted completes alone and treats the other as a peer
   it cannot reach yet, like a contact that is offline; the refusing side's
   router drops its frames (F-4), and the refusing side stops offering.
#### Local runs (before the first CI run)

Machine: 2 cores, Rust 1.97.1.

| Run | Result | Notes |
|---|---|---|
| 1 | every suite of `inim-node` (`--skip v1_fault_campaign --skip v1b`) with C2's code and OF1: all pass but B3 | finding 1; the path limited to lanes with a contact, B3 passes (121 s for `binding`) |
| 2 | CU1 … CU5, OF1 … OF6: CU3, CU5, OF6 FAIL | finding 5 (CU3's case moved to a Phase 3 pair), finding 3 (CU5), finding 4 (OF6) |
| 3 | CU1 … CU5, OF1 … OF6 PASS | `migration` 5 passed in 92 s, `offers` 6 in 114 s; values as in run 4 |
| 4 | full workspace (`cargo test --workspace --locked --no-fail-fast`, as CI), on `13b8ccf` + C2 (the crates are those of `934b043` + C2: the close-out of patch 2 changed documents only) | every test passed: 243 here (CI adds K8's second run: 244), 7 ignored as before; every name of C1 is `ok` (196, with `cu1` … `cu5` and `of1` … `of6`), every C8 line written (`CU1` … `CU5`, `OF1` … `OF6`, `B3`, `RT1` … `RT5`, `EN1` … `EN9`, `LK1` … `LK6`, `LN1` … `LN3`, `N6 sizes`, `V1 20 seeds … finding 10`); V1 (20 seeds, split seeds none, finding 10: withdrawn at the sender 56, delivered to a final member 0) and V1b (20 seeds, snapshots equal) pass unchanged; `migration` 5 passed in 94 s, `offers` 6 in 112 s, `binding` 6 in 123 s, `lanes` 3 in 78 s, `rotation` 5 in 141 s on this machine. Values: CU1 the contacts followed in 250 ms (one unknown `EVENT` each, the `card.update`); OF1 met in 750 ms (Alice relayed 4 frames); OF2 Dave dropped 2 offers under `never`; OF3 met 600.5 s after the group's creation with 7 copies dropped (run 3: 601 s, 8 copies; the retry jitter follows the random frame ids); OF4 Alice saw 2 offers from Carol to Bob (the one sent after her start and a later one) |

Also: `cargo clippy --workspace --all-targets --locked -- -D warnings`
clean, `cargo fmt --all -- --check` clean, `cargo +1.90.0 build -p
inim-core --all-targets --locked` (MSRV, the new migration) clean;
`git am` of the patch on a fresh clone of `934b043` gives the same tree.
In CI the count of `core` grows by the eleven tests (233 → 244).

#### Mutations (source restored after each; each killed by its CU or OF test)

| # | Mutation | Killed by |
|---|---|---|
| C2-M1 | an unknown Destination's `EVENT` acknowledged (to a contact of the lane) before a `card.update` binds it | CU2 |
| C2-M2 | no limit on unknown-Destination `EVENT`s a minute | CU2 |
| C2-M3 | the unknown-Destination path at every lane, also one with no contact | CU2 (finding 1) |
| C2-M4 | a `card.update` taken in any group | CU3 |
| C2-M5 | a card as old as the one held taken as newer | CU3 |
| C2-M6 | the migrated lane gets a new LeaseSet key | CU1 |
| C2-M7 | no A6 for the old remote after a `card.update` | CU1 |
| C2-M8 | an offer under `ask` taken without the user | OF2 |
| C2-M9 | no relay of an offer | OF1 (finding 2) |
| C2-M10 | an unanswered offer never sent again (its timer still moves) | OF3 |
| C2-M11 | an offered key already on a list of mine taken | OF5 |
| C2-M12 | an outstanding offer does not keep its lane open | OF6 |
| C2-M13 | the new Destination's cards dated now (not past the old ones) | CU5 (finding 3) |
| C2-M14 | an offer made inside a pump arms no resend | OF6 (finding 4) |

A first form of C2-M10 (no resend, its due time not moved) made the node
spin at the due instant, as C1-M3 did (B2 finding 6); the test never ended
and was stopped after 10 min; the form above is the one recorded.

#### Run of record

First run [50551344883](https://github.com/kidulinim/inim/actions/runs/50551344883) on `58fceaa` (C2): `core` success — C1–C9
ok, 244 tests (233 + CU1 … CU5, OF1 … OF6), every CU and OF line in
`p3-report.txt`; `p4-stand` invalid — P7, P8 failed on WP3 row TS17 alone
(`Destinations up without E3: ["alice 2"]`). From the router log: Alice's
enrollment Destination came up after her restart of TS11 (23:42:31) and was
closed by the node at its own closing time (`ENROLL_CLOSE_S` after the last
invitation settled, about 23:43) 3 s after its LeaseSet was accepted,
before E3; in patch 2's run the same steps took about 40 s longer and the
restart fell after that time. C2 neither opens nor closes an enrollment
Destination: a race in the row's rule since WP3 patch 1c, confirmed by the
first expert. Owner decision 2026-12-20: in TS10, TS17 and TS22 a
Destination the node closed (A2) after its last E5 up and before its E3 is
listed apart and does not fail the row (the first expert's patch, rule test
`up_without_e3_rule`). The run was not repeated.

Run of record [50639384884](https://github.com/kidulinim/inim/actions/runs/50639384884) on `3975a69` (that amendment on top of C2):
`msrv`, `core` (C1–C9 ok, 245 tests: 244 + the first expert's `up_without_e3_rule`) and `p4-stand` (P1–P9 ok, the stand at the first attempt; WP3 TS1 … TS22 PASS, TS10, TS17 and TS22 with nothing up without E3 and nothing closed by the node before E3) all success; `crates/inim-node`, `inim-core` and `inim-wire` are C2's (the amendment changes `stand.rs`, `core-evidence.sh` and documents). In `core` `cu1` … `cu5`, `of1` … `of6` and `b3_allowlist` are `ok`, their lines in `p3-report.txt` as in local run 4 (CU1 the contacts followed in 250 ms; OF1 met in 750 ms, Alice relayed 4 frames; OF2 Dave dropped 2 offers under `never`; OF3 7 copies dropped, met after 600.5 s; OF4 Alice saw 2 offers from Carol to Bob); V1 (20 seeds, split seeds none, finding 10: withdrawn at the sender 63, delivered to a final member 0) and V1b (20 seeds, snapshots equal) pass unchanged.

### Patch C2b — the end of an unanswered offer

Implemented 2026-12-20 (L3, second expert): `crates/inim-node`
(`node/offer.rs`, `db/offer.rs`, `NodeEvent::OfferExpired`), migration
`0008`; row OF7 of [p4-test-matrix.md](p4-test-matrix.md), fixed before
C2b's first run. C2's rows are unchanged (its first run was under way when
the gap was found). No register row closes (D06 on the stand, D10).

Found (written into ADR-005 C2 note 8):

1. **An unanswered offer had no end** (the first expert, reading C2 after
   it was delivered). C2 sent an unanswered offer again daily for as long
   as a group was shared, so its lane slot was held for ever and an extra
   lane that held only offers never got its closing time. An offer now
   expires 14 days after the first one (`OFFER_LIFETIME_S`).
2. **A late acceptance needs the key replaced** (before the code). Offers
   held for the user do not expire, so one can be accepted after the
   sender's offer expired and its private key was discarded; the sender's
   fresh offer then carries another key, which C2 dropped as
   `offer_known`, and the two would never meet. A peer met by offers now
   replaces its key and card with a newer offer's (C2b-M2).
3. **An idle node does not run the periodic lane check** (local run 1,
   OF7): `next_wake` arms the minute's maintenance only while the link is
   busy and does not include the 10 s lane check, so a lane emptied by an
   expired offer was not closed until some other wake. The lanes are now
   synchronised when an offer ends (expired, no group shared, refused)
   (C2b-M4).
4. **Migration `0007` is in `main`**: the expired members get a table of
   their own in a new migration `0008`; `0007` is not edited (its checksum
   is part of the schema check, AC-P2-D06).

#### Local runs (before the first CI run of C2b)

Machine: 2 cores, Rust 1.97.1.

| Run | Result | Notes |
|---|---|---|
| 1 | OF7 FAIL | finding 3: lane 2 still open 5 min after the expiry |
| 2 | OF7 PASS | 7 s for 15 days of simulated time; Bob's offer sent again 20 times before it expired |
| 3 | every suite of `inim-node` (`--skip v1_fault_campaign --skip v1b`) on `58fceaa` + C2b | every test passed (77, OF7 among them): `offers` 7 passed in 155 s, `migration` 5 in 105 s, `lanes` 3 in 85 s, `binding` 6 in 125 s; LN1 … LN3 and B3 unchanged |

Also: `cargo clippy --workspace --all-targets --locked -- -D warnings`
clean, `cargo fmt --all -- --check` clean, `cargo +1.90.0 build -p
inim-core --all-targets --locked` (MSRV, migration `0008`) clean;
`cargo test -p inim-core --locked` passes (the migrations apply, in order,
with their checksums). In CI the count of `core` grows by one (OF7):
245 → 246.

#### Mutations (source restored after each; each killed by OF7)

| # | Mutation | Killed by |
|---|---|---|
| C2b-M1 | an unanswered offer never expires (and its wake no longer counts the expiry) | OF7 |
| C2b-M2 | a peer met by offers offering another key is dropped (`offer_known`) | OF7 (finding 2) |
| C2b-M3 | an expired member offered again by the group scan | OF7 |
| C2b-M4 | no lane synchronisation when an offer ends | OF7 (finding 3) |

A first form of C2b-M1 (the expiry skipped, the wake still at it) made the
node spin at the due instant, as C2-M10's first form; stopped after 10 min,
the form above is the one recorded.

#### Run of record

[50656747578](https://github.com/kidulinim/inim/actions/runs/50656747578) on `2774432` (C2b, on the close-out of C2), the first run:
`msrv`, `core` (C1–C9 ok, 246 tests: 245 + OF7) and `p4-stand` (P1–P9 ok,
the stand at the first attempt; WP3 TS1 … TS22 PASS, TS10, TS17 and TS22
with nothing up without E3 and nothing closed by the node before E3) all
success; the tree is the one delivered. In `core` `of7_unanswered_offer_expires`
is `ok` with its line in `p3-report.txt` as in local run 2 (Bob's offer sent
again 20 times until 1 209 600 s after it was made, both offers expired
with one `OfferExpired` each, lane 2 closed, no new offer for a day nor
after Bob's restart, Carol's late acceptance answered by Bob's fresh offer
and the key replaced, they met in the new lane 2); CU1 … CU5, OF1 … OF6,
LN1 … LN3 and B3 `ok` as before; V1 (20 seeds, split seeds none) and V1b
(20 seeds, snapshots equal) pass. V1's numbers for finding 10, which are
not criteria, were 76 at the sender and 4 delivered to a final member:
inside Phase 3's spread of 50–73 and 0–8 for the second one, the first
slightly above it; V1 runs `SimNet::new` pairs, where no offer is made.

### Patch D1 — a request after E3, refusals matched by their remote

Implemented 2026-12-21 (L3, second expert), on the first expert's patch
"Row LN4, the shared stand code, WP4 patch D2's stand wiring" (`f280e31`,
closed out in `ca00f94`): `crates/inim-node` (`node/enroll.rs`, `node/rotation.rs`,
`node/dests.rs`, `node/revoke.rs`, `node.rs`), no migration; rows RQ1 and
RF1 and the amendments of EN7 and RT4 of [p4-test-matrix.md](p4-test-matrix.md)
(the owner decisions of 2026-12-20), fixed before D1's first run. No
register row closes (patch D2, on the stand).

Found (written into ADR-005 "Implementation notes (patch D1)"):

1. **An enrollment's refused A3 never came again** (before the code). C1
   brought a refused A3 again only for a rotation; the requester's A3 with
   `kAB` or the inviter's accepting A3 with `kBA`, refused, left the
   enrollment waiting for an E3 that never came, to its bootstrap expiry.
   Now it comes again as a newer version after the same backoff (D1 note 2;
   RQ1 (d) … (f); D1-M2, D1-M6).
2. **Only a rotation's A5 was matched** (before the code). C1's 30-second
   match covered a rotation's A5 alone: a refused A5 of a start, an
   enrollment, a migration or an offer was never handed out again, and the
   peer stayed unreachable until the next start. A first form of D1 matched
   E8's remote to a peer of the lane; reading it again before delivery, the
   enrollment's own A5s (the requester's credential for the enrollment or
   link Destination, the inviter's at that Destination) were left out, so a
   refused one still ended the enrollment at its expiry. Now any A5 whose
   credential the Destination's desired state holds for that remote comes
   again with the credential held then (D1 note 3; RF1 (a), (d), (e);
   D1-M3, D1-M7, D1-M8).
3. **A refused A6 failed every revocation pending on its lane** (B2, E8
   without a remote). Now only the revocation whose credential it was
   (D1 note 4; RF1 (c); D1-M5).
4. **A send while its A5 is refused gets E8 `UnknownRemote`** (local run 1,
   RF1 (a)): between Bob's refused A5 and the A5 again the simulated
   transport refused his A7 to Alice's lane, as ADR-025 says; the frame
   layer sends it again. RF1 allows these A7s before the A5 comes again,
   nothing else. On the stand a refused A5 is an E8 anyway, so such a run
   is never clean; nothing to change in the node.
5. **EN7's new clause passed on main's node** (local run 3). Its case used
   the invitation before the inviter's enrollment Destination was
   published (delay 6.5 s), so the request's first datagram came late for
   that reason alone. The case now uses it once that list is published (as
   RQ1); on main's node the clause then fails (the request at the
   millisecond of the A3), on D1 it passes.
6. **D1-M6 survived the first form of RQ1** (mutations). After a start the
   request waits for the lane's current version; waiting for version 0
   instead looked the same in RQ1 (c), the lane's E3 being the first E3
   after the start anyway. It differs when the start's A3 of that lane is
   refused: with 0 the enrollment no longer counts as waiting, the A3 does
   not come again and the request never leaves. Clause (d) added; D1-M6
   killed.

#### Local runs (before the first CI run)

Machine: 2 cores, Rust 1.97.1.

| Run | Result | Notes |
|---|---|---|
| 1 | the existing suites on D1's code | every test passed: `enrollment` 9 in 270 s, `lanes` 3, `links` 6, `migration` 5, `offers` 7, `rotation` 5 (35) |
| 2 | RQ1 FAIL, RF1 FAIL | RQ1 (c): the test took the actions after the restart call, which already holds the start's A3 (test fixed); RF1 (a): finding 4 |
| 3 | RQ1 PASS, RF1 PASS (80 s); RT4, EN7 PASS | the request 6 500 ms after the A3 with `kAB` (one-time and link); a refused A3 again 3 000 ms (requester) and 3 750 ms (inviter) later; a refused A5 again 3 000 ms later; RT4's late E8 (40 s): the A5 again 3 250 ms later |
| 4 | D1's tests on main's node (`src` of `85c3941`) | RQ1, RF1 and RT4 FAIL, as they must; EN7 PASS: finding 5 |
| 5 | EN7 with the fix | FAIL on main's node, PASS on D1 |
| 6 | RQ1 with (d) | PASS: the start's A3 again 3 500 ms after its E8, the request after that version's E3 |
| 7 | RQ1, RF1 with the exact A5 match and RF1 (d), (e) (finding 2) | PASS in 137 s: the requester's A5 for the enrollment Destination again 3 000 ms after its E8 (1 send refused before), the inviter's at that Destination 3 750 ms after (4 sends refused before) |
| 8 | the workspace as job `core` runs it, on the first expert's patch + D1 | `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings` clean; `cargo test --workspace --locked --no-fail-fast`: 253 passed, 0 failed, 16 ignored; every name of `core-evidence.sh` CRITERIA (206) `... ok`; `faults` (V1, V1b) 9 passed in 1 837 s, `lanes` 4 (LN4 with D1), `refusals` 2 in 129 s, `rotation` 5, `enrollment` 9 |

#### Mutations (source restored after each; each killed by the row named)

| # | Mutation | Killed by |
|---|---|---|
| D1-M1 | a request leaves at once (no wait for its lane's E3) | RQ1 (a), EN7 |
| D1-M2 | an enrollment's refused A3 not brought again | RQ1 (e) |
| D1-M3 | a refused A5 brought again only for a rotated credential | RF1 (a) |
| D1-M4 | a refused A5 matched by its Destination, not its remote (the first credential held there) | RF1 (b) |
| D1-M5 | a refused A6 fails every revocation of its lane | RF1 (c) |
| D1-M6 | after a start a request waits for version 0 | RQ1 (d) (finding 6) |
| D1-M7 | the A5 again only for a rotated credential (at the retry) | RF1 (a) (RT4 passes: its credential is rotated) |
| D1-M8 | a refused A5 matched only to a peer of the lane (D1's first form, finding 2) | RF1 (d) |

#### Run of record

[50733391188](https://github.com/kidulinim/inim/actions/runs/50733391188) on `ae99a3c` (D1 on the close-out of LN4), the first run:
`msrv`, `core` (C1–C9 ok, 254 tests: 252 + RQ1 + RF1) and `p4-stand`
(P1–P11 ok, the stand at the first attempt; WP1, the four ELS modes, WP3
TS1 … TS22 and WP5 RD1 … RD9 PASS; `wp4 skipped: no stand_wp4.rs`) all
success; the tree is the one delivered. In `core` `rq1_request_after_e3`
and `rf1_refusals_matched_by_remote` are `ok` with their lines in
`p3-report.txt` as in local run 7: the request 6 500 ms after the A3 with
`kAB` (one-time and link), the start's refused A3 again 3 500 ms later, the
requester's 3 000 ms, the inviter's 3 750 ms; the refused A5s again 3 000 ms
(start, requester) and 3 750 ms (inviter) later; `en7_transport_contract`
with its new clause (the request 6 500 ms after the A3 with `kAB`) and
`rt4_interrupted_rotation` with its new case (the A5 again 3 250 ms after an
E8 40 s late) `ok`; V1 (20 seeds, split seeds none) and V1b (20 seeds,
snapshots equal) pass. V1's numbers for finding 10, which are not
criteria: 59 withdrawn at the sender, 0 delivered to a final member.

### Patch D2 — WP4's rows on the fork stand

Implemented 2026-12-21 (L3, second expert), on D1: the test `stand_wp4`
(`crates/inim-transport/tests/stand_wp4.rs`, rows SD1 … SD11 of
[p4-test-matrix.md](p4-test-matrix.md)) on the first expert's shared stand
code and its `p4-stand.sh` block; no change to the node, the transport or
the CI scripts. The register rows it is the evidence for (AC-P4-D03, D04,
D06, D08, AC-T-04, AC-T-05, AC-T-10, AC-T-30) close with its run of record.

Found while building it on a local stand (the same router: upstream i2pd
2.61.0 at the pinned commit with the fork's 22 patches, test-hook build;
the same `e1-stand.sh`, the same `cargo test` line as the job):

1. **A replaced request counts against the hour** (local run 1, SD9). The
   link logs every request it takes (`link_arrival`), a newer request that
   replaces a queued one too (B2, as designed); the test had counted
   distinct requesters, so its 20th was dropped. SD9 now sends link 2
   twenty distinct requests and the 21st, and tries the replacement and the
   duplicate at link 1.
2. **An unanswered offer keeps a lane from migrating for up to 14 days**
   (local run 1, SD7 at the time). `migrate_lane` waits until every offer
   placed in the lane is settled (ADR-005 C2 note 1), and an offer to a
   member who never answers (`never`, or `ask` without a decision) is
   settled only by its expiry, `OFFER_LIFETIME_S` = 14 days (C2b); an
   outgoing link request holds its lane the same way. Here Carol's offer to
   Dave (`never`) held her lane 1. The migration row now runs before the
   offers (SD6). Not a change of D2: recorded for the owner, with a
   proposal (below).
3. **A block closes the requester's sessions at the router** (local run
   1, SD8). Blocking X clears its credential at the link (A6), and the
   fork's patch 0001 closes the router's sessions with X: X's next request
   on its old session never reaches the node. Its request to the other link
   (a new session) reaches the node and is dropped (`enroll_blocked`). SD8
   requires that nothing of X is stored, by whichever layer drops it.
4. **The rotation window on real routers is set by the router's
   publication interval** (local runs 2 and 3, SD5). Erin handed the list
   of 78 keys without `kAB` 12.4 s after using Bob's invitation, its E3
   came at 39.4 s (run 3: 37.4 s) and Bob switched 55 ms after it: 25–27 s
   in which only Bob's live session carries his messages (ADR-025
   "Capacity of a lane"). Most of it is the router: a LeaseSet handed less
   than 20 s after the Destination's previous submission waits a full 20 s
   (i2pd 2.61.0 `PUBLISH_MIN_INTERVAL`, `libi2pd/Destination.h:45`,
   `Destination.cpp:724`); Erin's list with `kAB` had gone out shortly
   before. The message Bob sent at 12.4 s arrived once.
5. **77 requests that never resolve cost Erin's lane nothing it needs**
   (SD5): her transport made 539 … 616 failed lookups over a run
   (`lookup_failed`, runs 1 and 2) and dropped 616 … 693 sends
   (`send_dropped_unresolved`, the 5 s hold after a failed lookup); her
   enrollment by Bob, the rotation and the messages were unaffected, and no
   E8 or E2 came.

**Proposal for the owner (finding 2):** a small patch D3 after D2's run,
in the node: an unanswered offer and an outgoing link request no longer
make a lane busy for `migrate_lane`; after the migration an offer is sent
again with the lane's new card and a link request's card is replaced at its
next resend, so a lane can always move (a lost device must not wait two
weeks for a member who ignores offers). No row changes; one new row on the
simulated network.

#### Local runs (before the first CI run)

Machine: 2 cores; the router built here as the job builds it.

| Run | Result | Notes |
|---|---|---|
| 1 | SD1 … SD4, SD6 (offers then), SD10, SD11 PASS; SD5, SD7, SD8, SD9 FAIL | 32.5 min. SD5: Bob's switch looked for before it could come (the test now waits for Erin's E3 and the switch before the lookups); SD7: finding 2; SD8: finding 3; SD9: finding 1 |
| 2 | all 11 PASS | 22.1 min (1 328 s). SD1: request 5.06 s after use, 3 ms after E3; SD5: finding 4; SD6: Alice bound Carol's new Destination, router allowlist 3 → 3, `card_updated` +1; SD9: 20 queued, the 21st `link_rate`; SD10: the revoked link still resolved, nothing arrived |
| 3 | all 11 PASS | as the job runs it (no `--nocapture`), on the delivered file: 21.9 min (1 314 s), the stand at the first attempt; `p4-evidence.sh`'s P11 block on its output: `wp4: rows from crates/inim-transport/tests/stand_wp4.rs`, no failure. SD1: request 6.04 s after use, 1 ms after E3; SD5: the list without `kAB` at 12.4 s, its E3 at 37.4 s, Bob's message at 12.4 s, his switch at 37.5 s, delivered once; SD6: router allowlist 3 → 3; SD11: E8 [], E2 0, E6 0 |

#### Run of record

[50760431926](https://github.com/kidulinim/inim/actions/runs/50760431926) on `f8b1579` (D2 on the close-out of D1), the first run:
`msrv`, `core` (C1–C9 ok, 254 tests, `stand_wp4` ignored there) and
`p4-stand` (P1–P11 ok, every stand at the first attempt; WP1, the four ELS
modes, WP3 TS1 … TS22 and WP5 RD1 … RD9 PASS; `wp4: rows from
crates/inim-transport/tests/stand_wp4.rs`, `wp4 rc=0 seconds=1354`) all
success; the tree is the one delivered. `p4-wp4.txt`: SD1 … SD11 PASS.
The numbers, which are not criteria (times from the use of the invitation):

- SD1: E3 of Bob's list with `kAB` at 25.0 s, his first A7 to the
  enrollment Destination 1 ms after it (finding 6); `ik` resolved before
  use and failed twice after; Alice–Bob 0.12 s.
- SD2: the claim `pending` and listed after the first restart, `accepted`
  with no A7 to Carol's lane at the second; one contact row and one 1:1
  group on each side; Alice–Carol 0.09 s.
- SD3: Dave accepted, his card naming Alice's lane 1; Frank rejected, one
  A6 at link 1; Alice's lane 1 list 2 → 3 keys (Dave's added).
- SD4: for Bob and for Dave one list step of the same size, `kAB` failing
  twice, the new key resolving at once.
- SD5: Erin's list of 78 keys without `kAB` at 12 952 ms, its E3 at
  38 010 ms (the window 25.1 s, finding 4); Bob's message at 12 962 ms,
  delivered once; his switch at 38 077 ms, 67 ms after the E3; Erin's lists
  at most 78 keys, no E8.
- SD6: migrated at the first call; at Alice 3 datagrams from the new
  Destination, 0 from the old; router allowlist 3 → 3 keys; the first
  message after the migration 3.6 s (a new Destination's first session),
  the others 0.08 … 0.12 s.
- SD7: Bob held Carol's offer, Carol Bob's, Dave refused 2; each lane
  resolved for the other only after its owner accepted.
- SD8: 23 made-up requesters with tunnels; X's new request to link 1
  dropped by the router (finding 3), its request to link 2 by the node;
  Bob's revocation `[A4, A6, A3]`, `router_confirmed`; Henry enrolled.
- SD9: 20 queued at link 2, the 21st `link_rate`; at link 1 a replacement
  and a duplicate.
- SD10: link 1 revoked with A2; its LeaseSet still resolved, nothing
  arrived (finding 7).
- SD11: E8 none, E2 0, E6 0; every Destination up got E3.

Found in the run of record:

6. **A request can wait for the router's publication interval too**
   (SD1). Locally Bob's request left 5.1 and 6.0 s after the use; in the
   run 25.0 s, 1 ms after E3 of his list with `kAB`, as D1 requires. 25 s
   is finding 4's shape: a LeaseSet handed less than 20 s after the
   Destination's previous submission waits for `PUBLISH_MIN_INTERVAL`. The
   most likely earlier submission is Bob's lane at the start or a
   republication after a tunnel change; the job does not log the router's
   submissions, so which one is not known. For users: an invitation used
   right after the profile starts or its lane changes may take up to about
   27 s before its request leaves. No change proposed.
7. **A revoked link stays resolvable until its last LeaseSet expires**
   (SD10, as in local run 2). A2 closes the link's Destination and its
   tunnels, so nothing arrives (SD10 passed), but the floodfills keep the
   last LeaseSet until it expires. It tells a holder of the link only that
   the link existed, which the holder already knew. No change proposed.

### Patch D3 — `HELLO` when a lane opens, a revoked invitation, a migration offers and link requests do not hold

**Status:** **complete** — CI run of record
[51124962007](https://github.com/kidulinim/inim/actions/runs/51124962007)
on `7c5512d` (end of this section). No register row closes with it.

Implemented 2026-12-21 (L3, second expert), on the first expert's patch 5b
with its NU5 amendment (`062ad71`): `crates/inim-node` (`node/hello.rs` new, `node/dests.rs`,
`node/enroll.rs`, `node/links.rs`, `node/card.rs`, `node/offer.rs`,
`node.rs`, `link.rs`, `db/enroll.rs`, `sim.rs`), migration
`crates/inim-core/migrations/0009_invite_revoked.sql`, its entries in
`crates/ci/core-evidence.sh`, the made-up requesters of
`crates/inim-transport/tests/stand_wp4.rs` (finding 13); rows HL1 … HL4, IR1, MG1, MG2 of
[p4-test-matrix.md](p4-test-matrix.md), fixed before D3's first run. No
register row closes. The owner's decision of 2026-12-21 (what `HELLO` tells
contacts) is in ADR-005 "Implementation notes (patch D3)" note 1. A
preliminary D3 went to the first expert only; his stand run of it with his
patch 5c (finding 10) reworked the `HELLO` and the frame layer's pacing
before this D3 (ADR-005 D3 notes 1, 2, 6).

Found (written into ADR-005's notes):

1. **The `HELLO` itself arrives even where it is needed** (i2pd source,
   before the code). A contact's router that still holds a session younger
   than 120 s with the lane's static key keeps it when the lane's New
   Session comes (`GarlicDestination::AddECIESx25519Session` refuses to
   replace it), but `ECIESX25519AEADRatchetSession::HandleNewIncomingSession`
   hands the payload up all the same (`HandlePayload` after the add,
   `libi2pd/ECIESX25519AEADRatchetSession.cpp`). So the `HELLO` reaches the
   contact's node, whose reset ends that session (D3 note 2).
2. **A reset's answers would have been a revocation's** (before the code).
   B2's revocations match E9 and a refused A6 by `remote_hash` only: a
   `HELLO` taken just before the user revokes that contact would have given
   the revocation the reset's E9 (its `sessions_closed`), or failed it with
   the reset's refused A6. The node now counts the reset A6s in flight per
   lane and remote and takes their answers first (HL2 (d), (e); D3-M6,
   D3-M7).
3. **`HELLO` to Phase 3 peers** (before the first test run). The first form
   sent `HELLO` to every peer of a lane, Phase 3 peers authorized by hash
   included, which hold no credential to reset; it only added datagrams and
   retries to Phase 3's tests. Now only contacts placed in a lane (made by
   enrollment or met by offers) get it and reset; local run 1 ran the
   existing suites on the first form and every test passed.
4. **A one-time request must still hold its lane** (before the code). The
   inviter keeps my request with my card in its claim, takes no other
   request of mine for that invitation (`enroll_conflicting_request`, B1),
   and answers to the card's lane: a rebuilt request would be dropped and
   the answer lost. Only requests to public links, which a newer request
   replaces (B2), are rebuilt; a one-time request holds the lane at most
   the invitation's lifetime (≤ 7 days) + 1 h, as before (CU5 unchanged).
5. **A link that accepted the old request** (before the code). If the link
   owner accepts my request while I migrate, the answer goes to the closed
   Destination and my new request is a conflict there: the enrollment would
   hang until the end of my bootstrap window (14 days). A link now takes a
   newer request from another Destination in place of an accepted one
   whose answer was not taken, rolling the acceptance back
   (`request_replaced`) and queueing the new request (D3 note 5; MG2;
   D3-M12). The rollback comes after the link's checks, so a request the
   hourly rate drops changes nothing.
6. **`revoked` needs its own table** (before the code). `invite_out.state`
   is checked against three values (migration 4) and SQLite changes a
   check only by rebuilding the table; a migration runs inside a
   transaction, where foreign keys cannot be turned off, and dropping
   `invite_out` would delete its requests (`ON DELETE CASCADE`). Migration
   `0009` adds `invite_revoked` instead; the invitation itself is settled
   as an expiry (D3 note 3).
7. **The enrollment Destination closes later than IR1 first required**
   (local run 3). A request answered `expired` is settled only when its
   answer is given up after its attempts (B1, about 200 s here), and the
   Destination closes `ENROLL_CLOSE_S` after that: 808 s after the restart.
   IR1's bound was `ENROLL_CLOSE_S` + 120 s from the restart; it is now
   1 800 s (changed before the first run; what the row shows is that a
   revoked invitation does not keep the Destination open).
8. **D3-M4 survived the first form of HL2** (mutations). With Bob silent
   since the text's last attempt, his `HELLO` made the text due through the
   frame layer's rule for a silent peer (B6), with or without the reset's
   `due_now`. HL2 (a) now has a datagram from Bob's lane 1 s before his
   start, so only the `HELLO` makes the text due; D3-M4 killed.
9. **A minute between two resets held back a restart's `HELLO`** (local
   stand run 1, WP3's rows on D3). Alice's core restarts three times within
   a few minutes (TS6, TS7, TS11). With the first form's limit of one reset
   a minute per contact, Bob took TS7's `HELLO` and held back TS11's, whose
   run of Alice he then could not reach on his stale session: Alice ↔ Bob
   in TS11 took 214 s (196 s in D2's run of record, before `HELLO`), while
   TS6 took 4.2 s (190.5 s before). The limit now is 5 s
   (`HELLO_RESET_MIN_MS`), against a duplicated or misused `HELLO`; two runs
   of one contact are further apart. Stand run 2, with Bob's counters
   printed by a local copy of `stand.rs` (not part of the patch): Bob took
   all three `HELLO`s, three resets, none held back; TS11 16.1 s. HL2 (b)
   now checks 2 s (held back) and 6 s (reset) after the first (changed
   before the first run).
10. **The preliminary D3's `HELLO` was lost on real routers** (the first
    expert's stand, 2026-12-21: the preliminary D3 with his patch 5c, rows
    NE6 and NE7, two runs; his evidence from the routers' logs and the
    nodes' counters). i2pd takes a New Session at a Destination only when
    more than 200 ms passed since the last one it took there, from any
    sender, and drops the others ("Incoming sessions come too often",
    `INCOMING_SESSIONS_MINIMAL_INTERVAL`, Garlic.cpp). From a reopened lane
    every datagram is a New Session at the contact's router: that router
    keeps its younger stale session ("… already exists"), hands the payload
    up all the same, and so never answers the new one. Four causes, his:
    the `HELLO` left through `emit`, outside the frame layer's gap, in the
    same pass as another datagram to the contact (a rotation's answer), and
    was dropped (NE6 failed in both runs, Alice `hello` 0); after a reset
    the contact was still warm in the frame layer and up to `WINDOW` = 8
    frames left at once, of which the other router kept the first (NE7 in
    run 1 failed although the reset was done); a lost `HELLO` was never sent
    again; and the simulated network had no such limit. Taken from his
    recommendations R1 … R4: one gap for every datagram to a cold peer (R1;
    D3 note 6); the peer cold again with its frames' retries anew at a reset
    and when a lane opens again (R2); the `HELLO` a frame first in its
    contact's queue, acknowledged, sent again with the frame layer's delays
    until acknowledged or the contact is heard, at most five times (R3; D3
    notes 1, 2); `ns_limit` in the simulated network, on in HL1 … HL4, and
    HL4 for a `HELLO` with other units to the same contact (R4). Two things
    differ from R3 (D3 note 2): the limit between two resets stays 5 s, not
    a minute (finding 9: a minute held back TS11's restart), and a `HELLO`
    within it is not answered — an `ACK` would stop the contact's retries
    without a reset, and a second restart within the limit would keep its
    stale session; unanswered, its retry after the limit resets. A retry of
    the `HELLO` that reset is recognized by its frame id and only
    acknowledged.
11. **The cold gap was exactly the limit** (i2pd source; R1's note
    proposed to keep it). i2pd's test is `ts > m_LastIncomingSessionTimestamp
    + INCOMING_SESSIONS_MINIMAL_INTERVAL` in milliseconds, strictly greater:
    two New Sessions exactly 200 ms apart lose the second, and the tunnels'
    jitter narrows a gap as often as it widens it. `COLD_GAP_MS` is 250 ms
    (D3 note 6), and `HELLO_GAP_MS` the same: the contacts of one lane answer
    its `HELLO`s about that far apart, each answer a New Session at the
    lane. On the simulated network, whose one-way delay is a fixed 250 ms,
    HL4 (a) loses no New Session with 250 ms and loses them with 200 ms
    (D3-M24).
12. **A `HELLO` to a contact that already reached the new lane cost three
    minutes** (local stand run 4, WP3's TS11 on the reworked D3; the
    routers' logs). Alice's core restarted; before her lane's E3 her node
    sent Carol a datagram, Carol's router took it as a New Session (its old
    session was older than 120 s) and Carol's answer reached Alice ("Reply
    received", 5 s before the E3). At the E3 Alice still sent Carol a
    `HELLO`. Carol's reset ended that working session at her router while
    Alice's router kept its side, younger than 120 s: from then on every
    datagram of Carol's reached Alice ("… already exists", the payload
    handed up) and every one of Alice's failed at Carol ("Can't handle
    ECIES-X25519-AEAD-Ratchet message"), until 120 s had passed and Carol's
    next New Session replaced Alice's side. Alice ↔ Carol took 190.5 s (TS11
    allows 420 s; 0.08 s in stand runs 1 and 2, where this did not happen);
    Bob, whose stale session was younger, was reset as meant (Alice ↔ Bob
    6.1 s). A contact heard on the lane since it opened now gets no `HELLO`
    (D3 note 1; HL1 (d); D3-M26). Left open: a `HELLO` already on its way
    when the contact's first datagram arrives still resets a session that
    works; the window is one trip through the tunnels, and the retries stop
    at that datagram. If the stand shows it, the lane could answer such a
    `HELLO`'s `ACK` with its own A6; not done now, because an `ACK` overtaken
    by the contact's next datagram would then end the session the contact
    is using.
    **Closed after the CI runs (2026-12-22).** The stand did show it: TS11,
    Alice ↔ Carol, 178 s in CI run 50999359834 (162.5 s in one local run),
    within the row's 420 s; 0.08 s, 0.15 s and 0.13 s in runs 51050435965,
    51090900172 and 51124962007. The `HELLO` is not the root of it (the
    first expert, from i2pd's source and in one process; repeated by the
    second): the opener of an ECIES session never confirms the New Session
    Reply, so a replier that hears nothing more over the session forgets it
    after 15 s (`ECIESX25519_SESSION_ESTABLISH_TIMEOUT`), while the opener
    goes on sending over it and lets no New Session take its place for 120 s
    (`ECIESX25519_RESTART_TIMEOUT`). **The long pauses come from that
    unconfirmed session**, in ordinary talk too: after one exchange and a
    pause of 20 s or 60 s, 10 of 10 messages of the opener were lost (the
    first expert, in one process). Fork patch 0024 corrects it (WP3 patch 3):
    the reply confirmed, 150 s in place of 15 s (corrected by 0025, WP3
    patch 4). **A session one side has
    lost is another case; D3's reset by `HELLO` (A6, then A5) covers it and
    stays**, with 0024 too, which keeps i2pd's 120 s. On `0022` the reset had
    a fault of its own (the first expert, in both routers' logs): when the
    `HELLO` came after the contact's new session was established, A6 ended
    that very session and what the contact sent over it for up to 120 s was
    lost: TS15 90 s in run 51050435965, within its 300 s. With 0024 the
    router then sends nothing more over that session but still receives over
    it for 180 s; the node is unchanged. Neither the lane's age
    in the `HELLO` nor the router's `session_up` is needed. Left for
    Phase 5: a limit between two resets of one contact that grows while
    resets follow each other (from 5 s, doubled up to about 5 minutes, 5 s
    again after an hour without a `HELLO`), so that a contact whose node
    restarts without end does not make its peers reset without end.
13. **A made-up requester's session ended under SD8's waits** (local stand
    run 5, WP4's rows on the reworked D3: SD9 FAIL "keyring:
    Refused(unknown_dest)", the other ten PASS). The `cli` router ended one
    of the 23 Destinations SD8 makes with "LeaseSet creation timeout
    expired. Terminate": i2pd ends a session that does not hand the
    LeaseSet it asked for within 10 s (`I2CP_LEASESET_CREATION_TIMEOUT`),
    and `stand_wp4.rs` (D2) answered those requests only inside its own
    loops, not while SD8 waited on the nodes (a revocation, Henry's
    enrollment) — 2 min 48 s after the Destinations were made, a new
    LeaseSet was asked for during such a wait. Not D3's node: D2's run of
    record and stand run 3 passed by luck. Each made-up requester's session
    is now answered by a task of its own at every moment (`stand_wp4.rs`,
    `Forged::pump`); the rows and their criteria are unchanged.

#### Local runs (before the first CI run)

Machine: 2 cores, Rust 1.97.1.

| Run | Result | Notes |
|---|---|---|
| 1 | the existing 82 tests of `inim-node` on D3's first form (finding 3) | all passed: `enrollment` 9 (371 s), `faults` 9 incl. V1 and V1b (2 472 s), `links` 6, `migration` 5, `offers` 7, `rotation` 5 incl. RT4, `refusals` 2, `lanes` 4, the rest as before |
| 2 | HL1, HL2 PASS; HL3 FAIL | HL3: the test looked for E3 strictly after Bob's start, which comes at the start's millisecond (test fixed). HL1: `HELLO`s 0, 200, 400 ms after the start's E3, again 1 000, 1 200, 1 400 ms after the bounce |
| 3 | HL3, MG1, MG2 PASS; IR1 FAIL | IR1: finding 7. HL3: the text 500 ms after the E3 of Bob's lane (node away and router restarted); the control without his `HELLO`: not delivered in 300 s, 11 datagrams dropped on the stale session. MG1: Frank's held offer named the new Destination 500 ms after the migration; the request rebuilt and sent at the publication of the new list with `kAB` |
| 4 | IR1 PASS | Bob `expired` 250 ms after the revocation; the enrollment Destination closed 808 s after the restart |
| 5 | HL2 PASS (finding 8) | Bob's `HELLO` 250 ms after his start; A6, A5 and the text again at that instant |
| stand 1 | WP3's TS1 … TS22 on D3 (the stand built as the job builds it, `p4-stand.sh`'s WP3 block) | all 22 PASS (1 082 s). After a restart, Alice ↔ Bob: TS4 (`srv`) 4.5 s, TS5 (`cli`) 3.6 s, TS6 (Alice's core) 4.2 s, TS11 (Alice's core again) 214 s: finding 9. D2's run of record, before `HELLO`: 3.6 s, 132 s, 190.5 s, 196 s. TS12 (A4, A6, A3 for the lane, nothing else) PASS |
| 6 | HL1 … HL3 PASS with the 5 s limit | |
| stand 2 | WP3's TS1 … TS22 on D3 with the 5 s limit | all 22 PASS (793 s). TS4 3.4 s, TS5 25.4 s, TS6 11.6 s, TS11 16.1 s; Bob took Alice's three `HELLO`s with three resets (finding 9) |
| stand 3 | WP4's SD1 … SD11 on D3's first form with the 5 s limit | all 11 PASS (1 106 s) |
| 7 | HL1 … HL4 on the reworked D3 (finding 10), `ns_limit` on | HL2 FAIL, HL4 FAIL: the checks looked at the moment of the reset, before the text's unit left one gap later; Bob's text left before his lane's E3 (a lane is open before its LeaseSet is verified), so the `HELLO` cannot be his first datagram; the `HELLO` did not head a silent peer's retries when another frame had the same send order 0 (the link now ranks it first, D3-M22). Tests and the link fixed |
| 8 | HL1 … HL4 | all PASS. HL1: `HELLO`s 0, 250, 500 ms after the start's E3, again 1 000, 1 250, 1 500 ms after the bounce, none sent again, no New Session dropped. HL2: Bob's `HELLO` 250 ms after his start, Alice's `ACK` at the reset, her text 250 ms after it. HL3: delivered 1 000 ms after the E3 (node away) and 750 ms (router restarted); control: not delivered in 300 s, 12 datagrams dropped on the stale session. HL4: (a) both texts 1 000 ms after the E3, Bob's datagrams 250 ms apart until he heard Alice, no New Session dropped; (b) the same frame again 3.0–3.3 s later; (c) five attempts 2.6–3.4, 5.0–5.7, 9.6–13.8 and 20.4–23.5 s apart (in two runs; the frame ids, and with them the delays' jitter, differ from run to run); (d) one `HELLO`; (e) only the `HELLO` until Alice answered, no New Session dropped |
| 9 | the whole `inim-node` suite on the reworked D3 | 89 passed, 2 ignored (46 min): `enrollment` 9 (271 s), `faults` 9 (1 093 s), `groups` 4, `hello` 4, `links` 6, `migration` 5, `migration_d3` 2, `offers` 7, `rotation` 5, `refusals` 2, `revoke_invitation` 1, the rest as before. `binding` B5's cold gaps now 250 ms; clippy (`--workspace --all-targets -D warnings`) and `cargo fmt --check` clean |
| stand 4 | WP3's TS1 … TS22 on the reworked D3 | all 22 PASS (1 087 s). After a restart, Alice ↔ Bob: TS4 3.1 s, TS5 5.7 s, TS6 3.9 s, TS11 6.1 s; TS11 Alice ↔ Carol 190.5 s: finding 12 |
| stand 5 | WP4's SD1 … SD11 on the reworked D3 | SD9 FAIL (finding 13), the other ten PASS (1 287 s) |
| stand 6 | WP5b's NE1 … NE5 and the first expert's NE6, NE7 (his preliminary 5c, `git am` on the reworked D3; conflicts only in `core-evidence.sh`'s header and `PROJECT-STATUS.md`) | all 7 PASS: NE1 established in 62 s; NE3 a text 15 s after the unlock (114 s on his stand with the preliminary D3); NE4 36 s after the restart; NE6 24.8 s after the unlock and NE7 23.7 s after the start (60 s allowed; both FAILed on his stand with the preliminary D3), Alice `hello_reset` 1 and 2, `hello_limited` 0 |
| 10 | HL1 … HL4 with the rule of finding 12 | all PASS; HL1 (d): Carol heard 1 750 ms after the router's restart, the E3 6 000 ms after it, `HELLO`s to Bob and Dave only |
| 11 | the whole `inim-node` suite on the final D3 | 89 passed, 2 ignored (80 min on a slower machine than run 9; `faults` 9, `enrollment` 9, `hello` 4 among them); clippy and `cargo fmt --check` clean |
| stand 7 | WP3's TS1 … TS22 on the final D3 | all 22 PASS (844 s). After a restart, Alice ↔ Bob: TS4 2.9 s, TS5 3.7 s, TS6 5.6 s, TS11 4.7 s; TS11 Alice ↔ Carol 0.07 s (finding 12) |
| stand 8 | WP4's SD1 … SD11 on the final D3 | all 11 PASS (1 271 s); no made-up requester's session ended (finding 13) |
| stand 9 | WP5b's NE1 … NE5 and the first expert's NE6, NE7 on the final D3 | all 7 PASS: NE3 33 s after the unlock, NE4 14.6 s after the restart; NE6 45.3 s after the unlock — Bob's lane's E3 came 45 s after it (its LeaseSet stored at 19 s and again at 40 s, verified at 45 s), Alice's reset and the text within that second; NE7 30.7 s after the start; Alice `hello_reset` 1 and 2, `hello_limited` 0 |

#### Mutations

Each applied alone; the row's test must fail. D3-M1 … D3-M26 and D3-M1b
were all run again on the final D3 (`hello`, `revoke_invitation`,
`migration_d3`): 25 of 27 killed, D3-M1 and D3-M17 survive as equivalent.

| Mutation | Row | Result |
|---|---|---|
| D3-M1 `HELLO` after every E3, not only a lane's first since it opened | HL1 | killed on the first form (a `HELLO` before any start); survived on the final D3: equivalent, since only a lane's opening fills the set of contacts owed a `HELLO` (finding 12), so an E3 that follows no opening finds none — D3-M1b is the mutation that now means it |
| D3-M1b every E3 counted as an opening of its lane | HL1 | killed (a `HELLO` before any start) |
| D3-M2 no 250 ms between `HELLO`s | HL1 | killed (three at one instant) |
| D3-M3 the reset without A6 | HL3 | killed (the text not delivered) |
| D3-M4 the reset without making the contact's frames due | HL2 | survived the first form (finding 8); killed |
| D3-M5 no limit between two resets of a contact | HL2 | killed |
| D3-M6 a reset's E9 not taken by the reset | HL2 | killed |
| D3-M7 a reset's refused A6 not taken by the reset | HL2 | killed (Dave's revocation failed) |
| D3-M8 no `HELLO` after an E5 down | HL3 | killed (router restart: not delivered) |
| D3-M9 `revoke_invitation` without its row in `invite_revoked` | IR1 | killed (`expired`, not `revoked`) |
| D3-M10 an unanswered offer holds the lane | MG1 | killed (`lane_busy`) |
| D3-M11 link requests not rebuilt | MG1 | killed |
| D3-M12 an accepted link request never replaced | MG2 | killed |
| D3-M13 the offer not sent again after the migration | MG1 | killed |
| D3-M14 control datagrams (`ACK`, `KP_RESP`) handed at once, outside the frame layer (finding 10's cause) | HL2, HL4 | killed (the `ACK` and the text at one instant) |
| D3-M15 the gap to a cold peer only while a unit is in flight (as before D3) | HL2, HL4 | killed (gaps of 0 ms) |
| D3-M16 the contact not cold again after a reset (finding 10's burst) | HL2, HL3, HL4 | killed (HL3: the text not delivered with the New Session limit) |
| D3-M17 the contacts of a lane not cold again when it opens | HL1 … HL4 | survived: equivalent in every row — the rule for a silent peer (B6) holds the other frames behind the `HELLO` until the contact is heard, and hearing it makes it warm; kept for what it clears (units in flight, the retries' grown delays) |
| D3-M18 a `HELLO` never sent again | HL4 | killed |
| D3-M19 a reset `HELLO` not acknowledged | HL2, HL4 | killed |
| D3-M20 a `HELLO` within the 5 s acknowledged | HL2 | killed |
| D3-M21 `HELLO`s not stopped when the contact is heard | HL4 | killed |
| D3-M22 a `HELLO` ranked behind its contact's other frames for a silent peer's retries | HL4 | killed (attempt 3 18 s after the second) |
| D3-M23 a retry of the `HELLO` that reset not recognized by its frame id | HL2 | killed |
| D3-M24 `COLD_GAP_MS` 200 (as before D3) | HL4 | killed (New Sessions dropped) |
| D3-M25 `HELLO`s put in their queues after the frame layer's pass (the preliminary order) | HL4 | killed ((e): a text before the `HELLO` after the router's restart) |
| D3-M26 a `HELLO` also to a contact heard on the lane since it opened (finding 12) | HL1 | killed ((d): a `HELLO` to Carol) |

#### Run of record

[51124962007](https://github.com/kidulinim/inim/actions/runs/51124962007)
on `7c5512d`, one run for 5b, D3 and 5c, read by the second expert from
`ci-evidence` (`runs/7c5512d61f1062e4e4648efec6be595158ce9018/`): `msrv`,
`core` (C1–C9 ok, 277 tests) and `p4-stand` (P1–P13 ok, every stand at its
first attempt) success at the first attempt. Three runs came before it, none
of them red on a row of D3:

| Run | Commit | Result | Rows of D3 |
|---|---|---|---|
| 50999359834 | `4586a20` | `p4-stand` invalid on TS13 (its own count, corrected) | all PASS |
| 51050435965 | `c4fa1e2` | `core` invalid on Phase 2's E1 (`inim daemon stop`, corrected) | all PASS |
| 51090900172 | `58daecf` | `p4-stand` invalid: WP4's stand did not start (`e1-stand.sh`, corrected) | all PASS in `core`; SD1 … SD11 not run |

TS13, TS15, SD8 and SD10 count from the position of the call since
`c4fa1e2` (the first expert; no criterion changed).

The rows (`p3-report.txt`) and, not criteria, their numbers:

- HL1: `HELLO`s 0, 250 and 500 ms after the start's E3, 1 000, 1 250 and
  1 500 ms after the router's restart, none sent again; Carol, heard before
  the E3, got none.
- HL2: Bob's `HELLO` 250 ms after his start, the text again 250 ms after its
  `ACK`; Carol's and Dave's revocations took nothing of the resets.
- HL3: the text 1 000 ms after the E3 (node away) and 750 ms (router
  restarted); the control without a `HELLO` not delivered in 300 s.
- HL4: a lost `HELLO` again after 3 477 ms; five attempts 3.4, 6.8, 9.9 and
  25.3 s apart; no New Session dropped.
- IR1: Bob `expired` 250 ms after the revocation; the enrollment Destination
  closed 773 s after the start.
- MG1, MG2: the offer from the new Destination 500 ms after the migration,
  the request at the publication of its list; the accepted request replaced.
- On the stand, after a restart, Alice ↔ Bob: TS4 2.8 s, TS5 3.6 s, TS6
  3.9 s, TS11 5.6 s; Alice ↔ Carol in TS11 0.13 s (D2's run of record,
  before `HELLO`: 3.6 s, 132 s, 190.5 s, 196 s). NE6 and NE7: WP5 patch 5c.
- WP4's rows in 1 176 s; SD8's 23 made-up requesters all with tunnels
  (finding 13).

### Patch D4 — two people ask each other at once; a request given up; a revoked contact the router lets through

**Status:** **complete** — CI run of record
[51305656262](https://github.com/kidulinim/inim/actions/runs/51305656262)
on `4f004f3` (end of this section). No register row closes with it.

Implemented 2026-12-22 (L3, second expert), on the close-out of D3:
`crates/inim-node` (`node/enroll.rs`, `node/links.rs`, `node/card.rs`,
`node/revoke.rs`, `node.rs`, `db/enroll.rs`, `db/links.rs`,
`node/dests.rs`, `tests/crossed.rs` new; `tests/enrollment.rs`,
`tests/c2_sigkill.rs`), `crates/inim-wire` (the optional key `o` of
`ENROLL_RESP`, its vectors) with the independent checker
`crates/ci/contact-vectors.py`, its entries in `crates/ci/core-evidence.sh`;
no migration, no change to the transport, `inimd` or the CI jobs. Rows CR1 …
CR9, RV1 of [p4-test-matrix.md](p4-test-matrix.md), fixed before D4's first
CI run; before it CR1, CR3, CR5, CR6 and RV1 were made stricter after
mutations, and CR8, CR9 and the requests given up in CR7 were added after
the first expert's review (findings 4 … 7). No register row closes.

Found:

1. **Two people who ask each other at once lock each other out** (the first
   expert, reviewing ADR-024 with discovery by npub in mind). Confirmed on
   `4586a20`: with `auto_accept` at the same moment, and with `ask` when both
   users accept 20 s apart, each side accepts, each answer fails on
   `peer_lane.npub`, and neither side gets a group or gets out of it by
   itself (26 step errors in an hour). His first rule (withdraw on the
   request's arrival; the larger npub ignores requests meanwhile) broke a
   case that worked, one of the two invitations revoked, and left the `ask`
   case; mine (the larger npub holds the request until its own enrollment
   ends) hangs when the smaller's address is closed, as he pointed out. The
   rule taken needs neither a message nor a timer: ADR-005 D4 note 1.
2. **A revoked contact could still be read** (the first expert's finding in
   the fork, whose effect in the node he asked to check). When both sides
   opened an ECIES session at the same time, the router keeps one of them in
   its table, goes on receiving over the other, and
   `RevokeECIESx25519Session` ends only the one in the table; with the
   lane's F-4 allowlist on, and once the owner wrote over the session it
   opened itself, 100 of 100 messages of the revoked contact were handed to
   the core (in-process, fork `0001`–`0022`; his test and one of mine). The
   node took them for a contact's new Destination and showed their texts, of
   a blocked contact too. Fork patch 0024 closes it in the router (WP3 patch
   3, SY5 … SY7); D4's node refuses them whatever the router does (RV1).
3. **TS11 again** (D3 finding 12, closed there): the router's, fork patch
   0024; D3's reset by `HELLO` stays.
4. **The first form of note 1 hung on a request given up** (the first
   expert, reviewing the rule before he had the code: the larger npub gives
   its request up after the smaller has read it, the smaller accepts it, the
   larger accepts the smaller's). Confirmed with that form: with the smaller
   npub accepting, no group and nothing moving an hour later, each side with
   an accepted request; with the larger, all well. In invitations the order
   is harmless (one revoked instead of a request given up: CR4, CR3); a
   request can end that way today only by a block and an unblock, with
   discovery by npub also by withdrawing a search. The answer now names its
   sender's open request (`o`, ADR-005 D4 note 1); CR8, CR7.
5. **Asking again after giving up reached nobody** (found with finding 4).
   With the request given up accepted by the other side, a new one through
   any of its invitations or links was dropped (`enroll_already_contact`),
   up to 14 days; so on `main`, without crossing. And while both waited,
   both were listed, the dead one too. Only the newest request of an npub
   counts now (note 4); CR9. EN5's made-up request with another account's
   KeyPackage now carries the current time (it was a copy of the sender's
   earlier request, by its time the older one); its criterion is unchanged,
   and the request that waits is still there after it.
6. **A public link worked once per person** (found with finding 5).
   `use_invitation` returned success and did nothing for a link used before,
   whatever had become of the request: rejected, unanswered for 14 days,
   given up, or a contact both sides had removed. Now it asks again; a
   one-time invitation used before is refused with a reason (note 5); CR9.
7. **The end of one request took the key of the next** (CR7: seed 19 ended
   well but with an E8 in about one run of four, on the code of findings 4 …
   6; seen first in a debug build after 400 clean seeds). Two requests of
   one person through two one-time invitations share one credential at each
   end. The E8 was a refused `ACK`, without effect; followed up, the same
   fault proved to hang an enrollment, on `main` too: Bob, told that somebody
   else took the invitation, asks through another; a minute later his node
   forgets the first and with it the key, and his `ACK` of Alice's answer
   never leaves. On `9f31562`, with Alice accepting 10 s after he asked, one
   group; 300 s after, none an hour later, 13 E8 (ADR-005 D4 note 6); CR9.

8. **Phase 3's C2 could fail by its own timing** (`c2_sigkill_stress`; no
   product code). Its one invite (step 30) needs an answer of the invitee
   before anything is stored: an operation under way ends with the process
   (Phase 3, `Node::ops`). A kill between step 30 and that answer lost the
   invite, and the run ended with Carol outside the group
   (`UnknownGroup`): 2 of 6 runs on `9f31562`, 9 of 12 on D4's code, in an
   optimised build whose ninth kill falls right there; in CI's debug
   builds that kill fell elsewhere so far. The test now makes the invite
   again after such a kill, as a user would; the criterion is unchanged. 14
   of 14 pass, 13 of them with the kill at step 31.

Left open: a contact that only one side removed (ADR-005 D4, last
paragraph), for patch D10.

Local runs (2 cores): the `inim-node` suite 99 tests, all pass (89 before
D4, 10 new); CR7 2 480 times (seeds 0 … 39, 62 runs each; keys and ids
differ from run to run): all converge without an E8. The first form of note 1
converged in 300 seeds, for none of them held a request given up.
`inim-wire`'s rows and the Python checker pass on the extended vectors
(`ALL OK n=230`); clippy and rustfmt clean.

The local stand with D4's final node: on the fork `0001` … `0022` WP3 TS1 …
TS22, WP4 SD1 … SD11 and WP5 NE1 … NE7 all PASS; on `0001` … `0024`
(2026-12-23, a clean build) the same and TS23 (8.3 s, 1.0 s, 0.05 s), no E2
in TS17, TS22 or SD11, not even one handed before the allowlist changed. In a
run on `0022` before these, with the node as it was before finding 7, WP3
stopped at TS1: the E3 of Alice's first
enrollment list did not come in 180 s, before anything of D4's was done. The
routers' logs: `srv` never took the full RouterInfo of one of the stand's two
floodfills (it kept the copy of that router's first seconds, which does not
count as a floodfill), one store at the other was lost, and i2pd's
`LeaseSetDestination::Publish` then says "no more floodfills found" and
returns without a new attempt: the list went out 157 s later, with the next
change of its tunnels. In six other local logs `srv` or `cli` had both.
`0023` and `0024` do not touch that place. Reported to the first expert
(the stand and the fork are his).

Mutations (source restored after each). D4-M1 … D4-M21 ran first on the
whole of `tests/crossed.rs`: the rows listed are all that failed; every
mutation ran again on the final code, on one of its rows:

| Id | Mutation | Failed rows |
|---|---|---|
| D4-M1 | the larger npub decides | CR1 |
| D4-M2 | an answer always taken (`main`'s behaviour) | CR1, CR3, CR5, CR6, CR7 |
| D4-M3 | nobody rolls back | CR1, CR3, CR5, CR6, CR7 |
| D4-M4 | both roll back | CR1, CR3, CR5, CR6, CR7 |
| D4-M5 | a dropped answer acknowledged | CR5, CR7 |
| D4-M6 | asking is no consent, one-time invitations | CR3, CR5, CR7 |
| D4-M7 | asking is no consent, links | CR6 |
| D4-M8 | a waiting request not accepted when I ask | CR3 |
| D4-M9 | anybody accepted once I asked somebody | CR3 |
| D4-M10 | my open request not settled | CR1 … CR7 |
| D4-M11 | a contact's waiting requests not deleted | CR6 (added for it) |
| D4-M12 | nothing settled after a restart | CR5 |
| D4-M13 | the rollback reported as a failure | CR1 |
| D4-M14 | the used invitation reads `expired` | CR1 |
| D4-M15 | my request ends as `rejected` | CR1, CR3, CR4, CR5, CR6 |
| D4-M16 | a restart forgets the consent | CR5 (added for it) |
| D4-M17 | a revoked Destination not refused | RV1 |
| D4-M18 | the 1:1 group of a revoked contact not refused | RV1 |
| D4-M19 | requests of a contact listed | CR6 |
| D4-M20 | a late decision on a contact not refused | CR6 |
| D4-M21 | settled before the enrollment is established | CR5 |
| D4-M22 | an answer kept out also when it names no open request (the first form) | CR8 |
| D4-M23 | any open request counts, not the one accepted | CR8 |
| D4-M24 | the open request not named | CR1, CR8 |
| D4-M25 | a newer request replaces none of another invitation, one-time invitations | CR9 |
| D4-M26 | the same, links | CR9 |
| D4-M27 | an accepted request of the same link kept | CR9 |
| D4-M28 | a new request may carry the time of the last | CR9 (added for it) |
| D4-M29 | the same link asks nothing new (`main`'s behaviour) | CR9 |
| D4-M30 | a new request of a contact removed is a conflict | CR9 |
| D4-M31 | a contact removed under way holds up the next request | CR9 |
| D4-M32 | a used one-time invitation ignored | CR9 |
| D4-M33 | an older request of the same npub taken after the newer | CR9 |
| D4-M34 | an earlier request that waits stays beside the newer | CR9 |
| D4-M35 | the end of a request takes the key the next one needs, at the inviter | CR9 |
| D4-M36 | the same at the requester | CR9 |

36 of 36 killed (M11, M16 and M28 survived first; CR6, CR5 and CR9 got the
case that kills them).

#### Run of record

[51305656262](https://github.com/kidulinim/inim/actions/runs/51305656262)
on `4f004f3`, read by the second expert from `ci-evidence`
(`runs/4f004f35559a7e166edeccf70c955aeb78d91478/{core,p4}/51305656262-1/`):
`msrv`, `core` (C1–C9 ok, 288 tests) and `p4-stand` (P1–P13 ok, every stand
at its first attempt) success at the first attempt; it was D4's first CI run.

The rows (`p3-report.txt`) and, not criteria, their numbers:

- CR1: ten runs, both had accepted in 6 of them; CR2: four, in none; CR3:
  six with a decision asked for and none needed, two with the other's own
  invitation revoked; CR4: four; CR5: twelve crashes at the eight points
  and two where only the request being taken could make the contact; CR6:
  four; CR7: 20 runs with 20 restarts, both had accepted in 5, a request
  given up in 10, held accepted by the other in 6; CR8: eight; CR9: sixteen.
  One contact each way and one 1:1 group in every one.
- RV1: no text and no event of a revoked and of a blocked contact, whatever
  Destination its datagrams came from.
- On the stand, after a restart, Alice ↔ Bob: TS4 2.6 s, TS5 9.0 s, TS6
  4.9 s, TS11 8.6 s; Alice ↔ Carol in TS11 0.06 s; NE4 9.0 s; NE6 the text
  0.0 s after the lane's first E3, NE7 3.0 s.
  SD8's 23 made-up requesters all with tunnels; WP4's rows in 1 078 s.

### Patch D10.1 — a person found by npub; what a later request of a contact means

**Status:** implemented 2026-12-23 (L3, second expert); **complete** — CI
run of record [51442106032](https://github.com/kidulinim/inim/actions/runs/51442106032)
on `398e076` (end of this section). No register row closes with it: AC-P4-D10 and
AC-T-32 wait for the stand (patch D10.2).

On the close-out of D4. `crates/inim-wire` (`request_box`, frozen;
`vectors/box.v1.json`; the independent checker `crates/ci/box-vectors.py`),
`crates/inim-transport-api` (`netdb`: A8, A9, E10, E11; the role `Discovery`
gone), `crates/inim-node` (`keeper.rs`, `node/search.rs`,
`node/request_box.rs`, `node/standing.rs`, `sim_netdb.rs` and their tables
new; `node/enroll.rs`, `node/links.rs`, `node/card.rs`, `node/revoke.rs`,
`node/dests.rs`, `node/offer.rs`), migration `0010`. In crates of the first
expert only what does not compile or misleads otherwise: `inimd`'s
`node_api.rs` names the two new events and shows three new fields of a
request; one test line of `inim-transport` refuses lane 9 in place of the
role that is gone. Design and agreement: the experts' letters of 2026-12-22,
the first expert's of 2026-12-23 (findings 1, 2); rows BF1, BF2, BK1 … BK4,
BX1 … BX16, CR10 of [p4-test-matrix.md](p4-test-matrix.md), fixed before the
first CI run.

Found:

1. **An enrollment given up under way hung the other side** (the first
   expert, reviewing D4 with a campaign of his own: 9 of 118 random runs).
   Alice has taken Bob's answer and waits for the group; Bob thinks better
   of it and asks her by her link; she holds him as a contact and drops his
   request, 2 023 copies in 15 days. His rule closes it without a new field:
   a request later than the card I hold of its sender shows that it has me no
   more. It is now one rule at invitations, links and the box, on both sides
   (`node/standing.rs`; ADR-005 D10 note 4), with the two traps he named: a
   request of mine a second ahead of my own acceptance (my card in an answer
   is never older than my request), and a request rebuilt for a lane
   migration (none is while its inviter is a contact). A third showed up in
   CR10: a request made within the same second as the acceptance it takes
   back must be later than it, so everything a node signs for a person is
   later than the last thing it signed for that person.
2. **A contact that only one side lost** (left open by D4) is asked about, by
   npub, a link or an invitation, with the first expert's conditions
   (ADR-005 D10 note 5). Kept in a table of its own: the link by which the
   two met holds one row per person, and that row made the contact. The
   request must survive a restart: D4 deletes what a contact left waiting.
3. **Removing a contact left its unfinished enrollment running** (BX16,
   seeds 112, 291; on `main` too): an answer still went out, a group was made
   with somebody who is no contact, and its Welcome was sent again with the
   next enrollment, 17 times and more, to a KeyPackage that was gone. Ends
   with the contact now (note 6).
4. **After a crash the old group was taken for the new one** (reading the
   code with finding 2 in mind; on `main` for a contact revoked and enrolled
   again): the group of an enrollment is looked for among the groups shared
   with that person. Those shared before are remembered and left out (note
   7); BX14.
5. **A KeyPackage lives 30 days, a request up to a year** (measured: 30.00
   days). An owner who accepts while the seeker is away asked with one that
   was dead when the seeker came back, and every retry was refused. The
   request is made anew in time (BX13); a lane migration would have waited up
   to a year for it and does not.
6. **Two enrollments at once, each side with another idea of who asked
   last** (BX16 before the rule of finding 1): both waited up to a year.
   Decided by time on both sides (note 4); BX16, CR10.
7. **Wiping a box needs reading back.** A neighbour that had read the slot
   just before writes the cell back; a record under way lands after the
   wipe; a floodfill that was away brings an old one. BK4 wipes at every
   1.7 s of the first minute. What still turns up once is older than the
   contact and asks nothing.
8. **The keeper alone** (BK1 … BK4), before: a copy that lay well was put
   again on every look; the first copy could take the second one's slot, so
   that one cell was wiped and the other stayed; a refusal was told after
   minutes; without a network the wipe asked without end.
9. **Two contacts that both move their lane while they do not hear each
   other** never find each other again (BX16, seed 771; since patch C2): each
   sends its new card to an address the other has left. Not changed; written
   down in ADR-005 (they remove each other and look by npub).
10. **BX13 failed when it ran between 00:00 and 09:00 UTC** (the first
    expert, reading the patch; before the first CI run). A KeyPackage's 30
    days are counted by the machine's clock, the simulated network starts at
    nine in the morning of the next UTC day, so a request is made anew 23.6 to
    24.6 days after it was made, by the time of day of the run; the row asked
    for no less than 24. It says 23 now. The rows of `request_box.rs`,
    `crossed.rs` and `keeper.rs` were run with the machine's clock at 00:03,
    09:10 and 23:50 UTC: no other row depends on it.

Local results (2 cores, an optimised build unless said otherwise):

- Format (BF1): a bare request 329 bytes, the largest with the reserve 996 of
  1 022; the independent checker `ALL OK n=70`, its NIP-44 also against the
  NIP's own vectors.
- Keeping (BK1): seen by the 1st / 2nd / 3rd / 7th daily reading, a tenth of
  the floodfills lost every day: of 10 seekers 100 / 100 / 100 / 100 %, of 20
  93.1 / 98.8 / 99.4 / 100 %, of 50 48 / 65 / 75 / 92.5 %. The first expert's
  own model of 2026-12-22 gave the same picture.
- Two nodes: a request read 3 s after the box is switched on, the contact 15 s
  after the yes (BX1); live, seen after 129 s at worst (BX2); found on the
  sixth day, the contact 15 s after both are online (BX3); a refusing network
  told after 128 s, live through Java 126 s (BX4); ten at once all seen on the
  first day (BX6); looking for each other at once: one contact after 140 s at
  worst, by turns after 15 to 37 hours (BX8); 16 readings on 16 days, at least
  260 s from the boxes of others (BX9); back after 26 days: a contact after
  56 s (BX13). CR10: one contact within 127 s of the new request.
- Campaigns: on the final code 1 500 random runs of CR10 (an enrollment
  given up at any moment, losses to 40 %, restarts) and 2 000 of BX16 (ten to
  23 steps of searching, withdrawing, accepting, rejecting, giving up,
  removing, moving, restarting, cuts, floodfills lost): every one ends with
  nothing open and a group that carries texts both ways, no E8. Before that
  the same campaigns found findings 3 and 6, the comparison with the wrong
  clock (BX16, seed 705) and, with `main`'s rule, what finding 1 describes.
- The whole `inim-node` suite (121 tests, 99 before), `inim-wire`,
  `inim-transport-api`, `inim-core`, `inimd` and `inim-cli`: all pass, in the
  build CI uses; clippy and rustfmt clean; the MSRV build of job `msrv`
  passes with Rust 1.90.
- The local stand with D10's node (2 cores, fork `0001` … `0024`): WP3 TS1 …
  TS23, WP4 SD1 … SD11, WP5 NE1 … NE7 all PASS; TS23 0.05 s, no E2 in TS17,
  TS22 and SD11. It does not run the box: the transport has no A8 and A9 yet.

**The time of job `core`** (the first expert, 2026-12-23: two hours of 150
minutes). A sample of the new rows showed 95 % of their time in one place:
the engine's migrations, made anew for the two databases of every node of
every network. The simulated network now copies databases made once.
`request_box.rs` 1 490 s before, 193 s after (2 cores, the build CI uses);
`crossed.rs` 184 s with 12 tests, against 1 275 s with 10 on the runner of
run 51305656262; `faults.rs` 274 s against 1 338 s.

Mutations (source restored after each), on the rows named:

| Id | Mutation | Failed rows |
|---|---|---|
| D10-M1 | the owner is not under the signature | BF1 |
| D10-M2 | a contact's later request dropped (as before) | CR10 |
| D10-M3 | given up, but asked about | CR10 |
| D10-M4 | the same at an invitation | CR10 |
| D10-M5 | my card may be older than my own request | CR10 |
| D10-M6 | a request may carry the time of my last answer | CR10 |
| D10-M7 | a lane moves while a crossing is open | — |
| D10-M8 | the group nobody joined is kept | CR10 |
| D10-M9 | removing a contact leaves its enrollment running | CR10 |
| D10-M10 | an answer given up is taken | CR10 (added for it) |
| D10-M11 | a contact lost by the other is never asked about | BX14 |
| D10-M12 | a contact that asks again is added without a question | BX14 |
| D10-M13 | a refusal is forgotten | BX14 |
| D10-M14 | every request of a person listed | BX14 |
| D10-M15 | the old group taken for the new one after a crash | BX14 |
| D10-M16 | the same where the group is waited for | BX14 |
| D10-M17 | the old access not revoked by a yes (link, invitation) | BX14 |
| D10-M18 | a search beside a request counts as giving up at once | BX8 |
| D10-M19 | an old cell asks about a living contact | BX8 |
| D10-M20 | a later request of mine does not settle an older one of its | BX8 (added for it) |
| D10-M21 | the box read at the screen whatever the setting | BX9 |
| D10-M22 | own and others' boxes at the same time | BX9 (added for it) |
| D10-M23 | the invitation of a request open to anybody | BX5 |
| D10-M24 | no limit on requests an hour | BX7 |
| D10-M25 | an older request taken after a newer | BX10 |
| D10-M26 | looking for somebody is no consent | BX15 |
| D10-M27 | the KeyPackage is not renewed | BX13 (no end) |
| D10-M28 | the person looked for may not ask again | BX13 |
| D10-M29 | a search ends with nothing wiped | BX1, BX12 |
| D10-M30 | the search goes on beside the contact | BX14, BX15 |
| D10-M31 | a cell of an unknown type is not kept | BX11 |
| D10-M32 | five days ahead, not seven | BX3 |
| D10-M33 | nothing is read back | BK3, BK4 |
| D10-M34 | both copies may lie in one slot | BK1, BK2, BK3, BK4 |
| D10-M35 | a neighbour's cells are overwritten | BK1, BK2, BK3, BK4 |
| D10-M36 | the wipe is not read back | BK4 (added for it) |
| D10-M37 | no waiting for a record under way before the wipe | — |
| D10-M38 | refused records ahead are not told | BX4 |
| D10-M39 | no short record on Java | BX4 (added for it) |
| D10-M40 | the box is not read at Java at the screen | BX4 |
| D10-M41 | what is asked for stays in the queue of the box after a block | BX15 (added for it) |
| D10-M42 | an ended invitation leaves the request of a lost contact waiting | BX14 (added for it) |

40 of 42 killed; seven survived first and got the case that kills them. The
two left change nothing a test can see: M7, because a lane with an
acceptance under way is held by that acceptance already (the condition is for
a contact made by an offer); M37, because the wipe looks again after it
(M36) and finds what landed late.

#### Run of record

[51442106032](https://github.com/kidulinim/inim/actions/runs/51442106032)
on `398e076` (D10.1 `cdb2a2b`, the first expert's correction of BX13 `2aaebde` and
fork patch `0025` on the close-out of D4), read by the second expert from
`ci-evidence` (`runs/398e0764346b1deb3c347898b69cad645dcaca48/{core,p4}/51442106032-1/`):
`msrv`, `core` (C1–C9 ok, 313 tests) and `p4-stand` (P1–P13 ok) success at the
first attempt; it was D10.1's first CI run.

The rows (`p3-report.txt`) and, not criteria, their numbers:

- BF1: a bare request 329 bytes, the largest 996 of 1 022; BF2: the
  independent checker `ALL OK n=70`.
- BK1, seen by the 1st / 2nd / 3rd / 7th daily reading: of 10 seekers
  100 / 100 / 100 / 100 %, of 20 93.1 / 98.8 / 99.4 / 100 %, of 50
  48 / 65 / 75 / 92.5 %. BK2: there at 30 of 30 hours of days 0 … 7, on none
  of the day after. BK4: 0 of 640 not seen.
- BX1: seen 3 s after the box is switched on, the contact 15 s after the yes;
  BX2: live, seen after 129 s at worst; BX3: found on day 6; BX4: told after
  128 s, through Java seen after 126 s; BX6: ten at once, all on the first
  day; BX8: both at once 140 s at worst, by turns after 15 to 37 hours; BX9:
  16 readings on 16 days, at least 247 s from the boxes of others; BX13: the
  contact 39 s after coming back.
- BX16: 20 random runs, each ends with one contact. CR10: 12 combinations,
  one contact within 127 s; 60 random runs, given up under way 50 times, the
  other holding a contact in 15 and its group in 2: nothing left open.
- On the stand, after a restart, Alice ↔ Bob: TS4 3.2 s, TS5 3.7 s, TS6 3.6 s,
  TS11 5.6 s; Alice ↔ Carol in TS11 0.11 s; NE4 28 s; NE6 the text 0.0 s after
  the lane's first E3, NE7 both 0.0 s after it. SD8's 23 made-up requesters
  all with tunnels; WP4's rows in 1 046 s. The box is not on the stand yet.
- Job `core` published its evidence 42 minutes after the push, against
  126 in run 51305656262: the simulated network copies its empty databases
  now (the runners differ in speed, too). `request_box.rs` 101 s,
  `crossed.rs` 94 s (1 275 s before).

### Patch D10.2 — a person found by npub on the fork stand

**Status: complete.** Implemented 2026-12-24 (L1, first expert), tests only; CI
run of record [51684346316](https://github.com/kidulinim/inim/actions/runs/51684346316) on
`47a629b`: C1 … C9 (385 tests), P1 … P16 ok, every stand at its first attempt.
Closes AC-P4-D10 and AC-T-32. SB1 found 79 s after her start on the sixth day,
contact 41 s after he was back; SB4 told after 5 s; SB10 seen after 117 s; the
ten rows in 1 703 s. New:
`crates/inim-transport/tests/stand_box.rs` (rows SB1 … SB10); the shared stand
code hands A8, A9, E10 and E11 between node and transport and can set a
node's clock on; `p4-stand.sh` runs the rows on a stand of their own,
`p4-evidence.sh` P16. Criteria:
[p4-test-matrix.md](p4-test-matrix.md), "Patch D10.2", agreed with the second
expert (his amendments to SB1 … SB8, his rows SB9 and SB10). No crate's code
changes.

What the first local runs showed:

1. **A LeaseSet of before outlives the days that are only on the nodes'
   clocks.** In SB1's first run the contact came 684 s after Bob was back:
   Alice, who said yes minutes (of the routers' time) after he had gone,
   still had his LeaseSet of then, and her router sent into tunnels that
   were no more until it ran out. After real days there is none. The row
   waits 11 minutes after he went before she says yes; the contact is there
   29 to 46 s after his return.
2. **SB10 needs P5.2.** With the node of WP3 patch 7, whose next try after
   nobody was reached comes five minutes later, it fails: the seeker's router
   was not there for 23 s, three operations answered with zeros, the request
   not seen in 300 s. With P5.2 it is seen after 119 s. Its first form, a
   search right after the router was started anew, passed without P5.2 (5 s):
   an i2pd started again reaches the floodfills it knows at once, so the row
   now starts the router after the first answer with zeros.
3. **What a reading is** (the second expert). A node whose question no
   floodfill answered asks again by itself, up to three times ten minutes
   apart. Counted by the number of A9, SB1 and SB6 could have failed with
   nothing wrong; they count the readings that at least one floodfill
   answered, and what a node does by itself has 900 s, room for one repeat.

The rows on the final code (P5.2's node, 2 cores, 1 701 s; twice before with
the node of WP3 patch 7 and P5.2's 30 s in it, 1 607 and 1 623 s, the same
picture) and, not criteria, their numbers:

- SB1: kept after 56 s; on the sixth day found 95 s after Alice's start, by
  one reading; contact 46 s after Bob was back.
- SB2: one contact 152 s after both began to look; SB8: asked again 10 s after
  the search, the new conversation 35 s after the yes; both keys left the
  allowlists and came back.
- SB3: four refused by their signature or because they are sealed to somebody
  else, one by its shape; Bob's own seen after 119 s, the contact 11 s after
  the yes, though Mallory had asked first.
- SB4: 64 of 64 slots held, a week ahead, after 79 s of the attacker's work;
  Bob told after 5 s; an invitation 33 s, a link 30 s meanwhile; on the first
  free day kept 121 s after his start, found 121 s after hers.
- SB5: ten put in 213 s, two at a time; the readings of the first day see all
  ten.
- SB6: one reading on each of four days; none in the six days it was off.
- SB7: seen after 121, 119 and 68 s; empty 52 s after the withdrawal; the
  unknown cell passed over 16 times and still in all eight slots.
- SB9: `today_only` said after 53 s, found the same day 1 s after the box was
  switched on; with nothing long taken live after 121 s, `blocked` said after
  121 s.
- SB10: seen after 119 s, the router there after 23 s.

The whole job `p4-stand` with the final code, in the three parts CI runs it in
([ci-p4-parts.md](ci-p4-parts.md)): 81 rows and the four `els*` modes green,
every stand at its first attempt; the parts put together by `p4-collect.sh`:
`P1-P16 ok`. P16 refuses a row that is missing or failed, a missing file, a
failed test, another exit code and a stand that did not start.

**Can the rows fail?** On a node spoiled on purpose, each row for its own
reason:

| Spoiled | Row | What it said |
|---|---|---|
| put four days ahead, not seven | SB1 | not found on the sixth day |
| looking for somebody is no consent to being asked by it | SB2 | no contact in 600 s: both requests wait for a decision |
| the signature of a request not checked | SB3 | foreign requests in her list |
| `blocked` never told | SB4 | not told that the box is blocked in 600 s |
| the neighbours' cells overwritten | SB5, SB7 | 5 of ten on the first day, 7 on the second; the unknown cell left in 3 of 8 slots |
| the box read at the screen while `off` | SB6 | 2 readings before it was switched on, 4 after it was switched off |
| `again` not said | SB8 | marked again=false |
| `today_only` never told | SB9 | not told that it lies there for today only |
| five minutes after nobody was reached (`main` before P5.2) | SB10 | not seen in 300 s |

## WP5 — `inimd` runs the router and the node (`crates/inimd`, `crates/inim-cli`)

### Patch 5a — the router under `inimd`

**Status:** **complete** — CI run of record
[50668837916](https://github.com/kidulinim/inim/actions/runs/50668837916)
on `85c3941` (implemented 2026-12-20, rebased 2026-12-21 on `c450a98`, the
close-out of WP4 C2b, without a code conflict). No register row closes with
it (AC-P4-D07's groundwork; spec §7.8's reseed options).

Run of record, verified by L2 in `ci-evidence`
(`runs/85c394157ca2bcf49957e1d7794f6c9c7d24fd66/{core,p4}/50668837916-1/`):
job `core` success, `C1-C9 ok`, 251 tests (246 + RU1 … RU5); job
`p4-stand` success, stand started in one attempt, `P1-P10 ok`, WP3's TS1 …
TS22 PASS (`wp3 rc=0`, 1286 s), `wp5 rc=0` (433 s), `wp5_leftover_routers
0`; `rd1` … `rd9` ok, `9 passed` in 371.34 s.

| Row | CI result (`p4-wp5.txt`) |
|---|---|
| RD1 | ready 0.3 s; process group = its pid; environment empty; `i2pd.conf` 0600, `router/` 0700, sockets 0600; transit on, 50 %, applied |
| RD2 | 5 s uninitialized without a router; ready 0.3 s after `initialize` |
| RD3 | one TCP listener (NTCP2, port 17128), no UDP socket, Unix listeners `i2cp.sock` and `ctl.sock` |
| RD4 | SIGKILL: new router ready 1.3 s later, restarts 1, `ended by signal 9` |
| RD5 | SIGSTOP: killed after three failed checks, new router ready 136 s later |
| RD6 | `shutdown`: `inimd` exit 0 in 0.8 s, router gone |
| RD7 | the leftover router stopped, new router ready 1.0 s after the start, `leftovers_stopped` 1 |
| RD8 | `INIM fork F-8: control channel cannot start: another process listens on …/router/ctl.sock`; restarts at 1.0, 3.0, 7.0 s (gaps 2.0 and 4.0 s); ready 8.3 s after the socket was freed |
| RD9 | 70 reseed downloads, each refused by the proxy; `info` while starting `Reseed: Failed to reseed from servers. Waiting for 30 seconds`; ready 180 s after `initialize`; TCP 28398 (NTCP2) and UDP 28398 (SSU2, the same port); no TCP off the host |

The same numbers as the local run (RD5 136 s, RD9 180 s): the timings are
the router's own (three health checks of 30 s plus 15 s, the reseed's 180 s).

What it adds (criteria in [p4-test-matrix.md](p4-test-matrix.md), WP5
patch 5a; design [p4-router.md](p4-router.md); ADR-008 "Implemented for
desktop and headless"):

- `crates/inimd/src/router.rs`: the options (`--router`, `--router-certs`,
  `--reseed-file`, `--reseed-proxy`, `--test-net`, `--router-loglevel`,
  `--router-log`), the generated configuration, the supervisor (start once
  the profile is initialized, ready by the control channel, health check,
  restart with backoff, stop), the stop of a router left by a killed
  `inimd`, the router's output kept in memory.
- `inimd`: `info.transport` from the supervisor, `info.transit.applied`
  from the router's read-back; the router stops before the profile is
  locked at shutdown. `inim daemon start` passes the router options on;
  `inim daemon stop` waits up to 40 s.
- Unit rows RU1 … RU5 (job `core`); rows RD1 … RD9 with the fork's router
  (`crates/inimd/tests/router.rs`, job `p4-stand` after the WP3 stand, no
  stand of their own); `p4-evidence.sh` P10.

Found on the way (both in the design, §3 and §5):

- i2pd 2.61.0 registers `reseed.verify` with default false and downloads
  reseed bundles over HTTPS without a certificate check: with the defaults
  a reseed is not authenticated. The generated configuration sets
  `reseed.verify = true` and the certificates; on the I2P network `inimd`
  refuses `.su3` reseeding without `reseed/*.crt`.
- On a first start i2pd opens I2CP and the control channel only after its
  reseed (`NetDb::Start`, synchronous, 180 s of retries): a first version
  with a ready limit of 120 s would have killed it during the reseed and
  started over forever. Local run: with a proxy that refuses, ready 180 s
  after the start (RD9). The limit is 30 min.

Local checks: `cargo fmt`, `clippy -D warnings` (`inimd`, `inim-cli`,
`inim-core`, all targets) clean; Rust 1.90 builds `inim-cbor`, `inim-core`,
`inim-ipc`, `inim-i2cp`, `inimd`, `inim-cli` (all targets, `--locked`);
`inimd` (RU1 … RU5, D1 … D7) and `inim-cli` (E1 … E3) pass; `Cargo.lock`
gains only `inimd`'s two workspace dependencies (tokio's feature `process`
adds no package).

Local run of RD1 … RD9 (router: the series `0001` … `0022` with
`-DINIM_TEST_HOOKS`, the command of `p4-stand.sh`; 371 s):

| Row | Result |
|---|---|
| RD1 | ready 0.3 s after `initialize`; argv exactly binary, `--conf=…`, `--datadir=…`; process group = its pid; environment empty; `router/` 0700, `i2pd.conf` 0600, sockets 0600; transit enabled 50 %, `applied` |
| RD2 | 5 s uninitialized: no `router/`, no process; ready 0.3 s after `initialize` |
| RD3 | one TCP listener (NTCP2, a random port), no UDP socket, Unix listeners `i2cp.sock` and `ctl.sock` |
| RD4 | SIGKILL: new router ready 1.3 s later, restarts 1, `ended by signal 9` |
| RD5 | SIGSTOP: three failed checks, killed, new router ready 136 s later (limit 180 s) |
| RD6 | `shutdown`: `inimd` exit 0 in 0.8 s, router gone |
| RD7 | the leftover router stopped (SIGTERM), new router ready 1.0 s after the start, `leftovers_stopped` 1 |
| RD8 | `INIM fork F-8: control channel cannot start: another process listens on …/router/ctl.sock`; restarts at 1.0, 3.0, 7.0 s (gaps 2.1 and 4.0 s); ready 8.2 s after the socket was freed |
| RD9 | 70 reseed downloads, each refused by the proxy; `info` while starting: `Reseed: Failed to reseed from servers. Waiting for 30 seconds`; ready 180 s after `initialize` without a restart; one TCP listener, one UDP socket (SSU2); no TCP off the host |

A first local run failed RD7 (the test waited for the socket file, which a
killed `inimd` leaves: it now waits until `inimd` answers) and RD9 (ready
limit 60 s against the reseed above; the row was written with 300 s and the
router's real behaviour before delivery). Each left one router running —
the case P10's `wp5_leftover_routers` counts in CI; stopped by hand here.

Mutations (each a local edit, the source restored after each, not in the
patch):

| Mutation | What it breaks | Caught by |
|---|---|---|
| MW1 | no own process group | RD1 |
| MW2 | the environment is passed on | RD1 |
| MW3 | a leftover router is not stopped | RD7 (the new router never starts: the old one holds the pid file) |
| MW4 | a router that does not answer is never killed | RD5 |
| MW5 | every restart waits 1 s | RU4 |
| MW6 | no `reseed.verify = true` | RU1, RU2 |
| MW7 | the router starts on an uninitialized profile | RD2 |
| MW8 | `info.transit.applied` inverted | RD1 |
| MW9 | the reason of a failed start is not the `INIM fork` line | RU5 |
| MW10 | `.su3` reseeding on the I2P network without certificates allowed | RU3 |

### Patch 5c — `invite.revoke`; a text after an unlock or a restart with `HELLO`

**Status:** **complete**, as is patch 5b — CI run of record 51124962007 on
`7c5512d` (end of this section). No register row closes with them.

Implemented 2026-12-21/22 (L2, first expert) on WP4 patch D3; criteria in
[p4-test-matrix.md](p4-test-matrix.md) "Patch 5c". `inimd`: `invite.revoke`,
`invite.list`'s `revoked` and `revoked_at`, `info.node`'s `counters`; `inim
invite revoke`; the test `stand_wp5c` on WP5b's stand; `p4-evidence.sh` P13.

Local stand runs (2 cores; fork router `0001` … `0022`; the WP5b/5c block of
`p4-stand.sh` as the job runs it). Times in seconds: the first E3 of Bob's
lane after the unlock or the start, and the text (NE7: both texts) after the
unlock or the start.

| Run | Node | NE3, NE4 | NE6 | NE7 |
|---|---|---|---|---|
| 1 | preliminary D3 | 114, 31 | FAIL: E3 16, no text at 60 | FAIL: E3 17, not both at 60 |
| 2 (5c rows only) | preliminary D3 | — | FAIL: E3 14, no text at 60 | PASS 21, before any `HELLO` |
| 3 | final D3 | 23, 12 | PASS: text 11.6 | PASS: E3 25.6, texts 25.6 |
| 4 (5c rows only) | final D3 | — | PASS: E3 31.1, text 31.6 | PASS: E3 25.6, texts 25.6 |
| 5 (5c rows only), control | final D3, no `HELLO` sent at all | — | FAIL: E3 38.1, no text at 98.4 | PASS 15.6 (see 3 below) |
| 6 (5c rows only), control | final D3, no `HELLO` after the restart | — | PASS: E3 22.1, text 22.6 | FAIL: E3 17.1, not both at 77.3 |
| 7 | final D3, the code of this patch | 23, 17 | PASS: E3 17.6, text 20.6 | PASS: E3 47.2, texts 48.7 |

The whole workspace suite with D3 and 5c as job `core` runs it (2 cores,
78 min): 275 passed, 0 failed, 19 ignored; every test of C1's list and every
report line of C8's but X6 (its own step) there; `cargo fmt --check` and
clippy clean.

Found:

1. **The preliminary D3's `HELLO` was lost to i2pd's New Session limit**
   (runs 1 and 2; one New Session per 200 ms at a Destination, "Incoming
   sessions come too often"): D3 finding 10 above.
2. **`info.node` showed the counters of the node's run before** until the new
   run's first pass (run 3: NE6 took the old `leaseset_verified` for the new
   lane's E3, 0.0 s after the unlock, and so counted its 60 s from the
   unlock). A start of the node now clears both sets of counters; run 4 is
   with that.
3. **NE7 stands on NE6.** In run 5 the session that Alice's router held with
   Bob's lane was older than 120 s when NE7 came, because NE6 had failed
   before it, and i2pd replaced it by itself. After a passed NE6 it is about
   half a minute old, and NE7 needs the restart's `HELLO` (run 6).
4. **What is left of the wait is the publication**: with `HELLO` the text is
   there 0 … 3 s after the E3, and the E3 comes 15 … 47 s after the unlock or
   the start (run 7's NE7 would have had 11 s left of the first form's 60 s).
   For WP6 to measure on the real network.

First run [50999359834](https://github.com/kidulinim/inim/actions/runs/50999359834)
on `4586a20` (D3 and 5c; the trees are the ones delivered): `msrv` and
`core` success (C1–C9 ok, 275 tests, NU5 as amended `ok`); `p4-stand`
invalid on one row of WP3, **TS13** (`a7_to_bob=1`). Every row of D3 and of
5b and 5c passed there: SD1 … SD11, NE1 … NE5, NE6 (the text 0.0 s after the
E3, 23.6 s after the unlock), NE7 (both texts 0.0 s after the E3, 14.5 s
after the start). The cause is the row's own counting: an ACK handed to Bob
just before the revocation carried the millisecond of the call and was
counted as sent after it
([p4-test-matrix.md](p4-test-matrix.md), correction of 2026-12-22). Tests
only: `crates/inim-transport/tests/`. Local stand runs with the correction
(2 cores, fork router `0001` … `0022`): WP3 TS1 … TS22 PASS in 730 s, WP4
SD1 … SD11 PASS in 1 125 s.

Second run [51050435965](https://github.com/kidulinim/inim/actions/runs/51050435965)
on `c4fa1e2` (that correction): `msrv` and `p4-stand` success (P1-P13 ok; TS13
`a7_to_bob=0`, every row of WP3, WP4, 5a, 5b and 5c PASS); `core` invalid on
one test of Phase 2, **E1**: `inim daemon start` right after `inim daemon
stop`. A fault of the product since Phase 2 that the runner's speed brought
out (its tests took 2.2 times as long as the run's before): `daemon stop`
returned before `inimd` had let go of the profile
([p2-test-matrix.md](p2-test-matrix.md), row E4). `daemon stop` now waits for
the owner lock.

Before the next run the tests that depend on real time (`cli.rs`,
`daemon.rs`, `node_rpc.rs`, `lifecycle.rs`, the unit tests of `inim-core` and
`inimd`) ran under a slow disk and a full processor made on purpose: one more
weak test, NU5 (7 of 8 rounds red), and its cause in `inimd`: the profile
locked by idle while a request was being served
([p4-test-matrix.md](p4-test-matrix.md), row NU9). With both corrections,
under the same load: `cli.rs` 10 of 10 rounds, `node_rpc.rs` 8 of 8,
`daemon.rs` 8 of 8, `inimd`'s unit tests 12 of 12; before them `lifecycle.rs`
20 of 20 and `inim-core`'s unit tests 5 of 5.
With the fork's router (local, 2 cores): RD1 … RD9 PASS, NE1 … NE7 PASS (the
text 3.0 s after the E3 in NE6, both 0.0 s after it in NE7). The rest of job
`core` was not run again: it does not use the changed code.

Third run [51090900172](https://github.com/kidulinim/inim/actions/runs/51090900172)
on `58daecf` (those corrections): `msrv` and `core` success (C1-C9 ok, 277
tests, E4 and NU9 among them); `p4-stand` invalid: every row of WP3, 5a, 5b
and 5c PASS, WP4's rows (SD1 … SD11) did not run, as neither of the two
starts of their stand succeeded: "ff pair gate: cannot read floodfill
identities". A fault of `i2pd-fork/scripts/e1-stand.sh`: it reads the second
floodfill's `router.info` right after launching it, and `i2pd` empties and
rewrites that file six times in its first 20 ms. All seven failed stand
starts in `ci-evidence` are this one; the second attempt had hidden the
others. The script now reads until the identity, which never changes, is
there (10 s at most). With the write made 10, 20 and 40 ms slower the old
script fails each time, the new one starts the stand each time. With the new
script WP4's block ran locally on this code: SD1 … SD11 PASS, 1 333 s.

**Run of record** for 5b, D3 and 5c: [51124962007](https://github.com/kidulinim/inim/actions/runs/51124962007)
on `7c5512d`, verified by L2 in `ci-evidence`
(`runs/7c5512d61f1062e4e4648efec6be595158ce9018/{core,p4}/51124962007-1/`):
`msrv`, `core` (`C1-C9 ok`, 277 tests) and `p4-stand` (`P1-P13 ok`) success at
the first attempt, every stand started at its first attempt.

| Row | CI result (`p4-wp5b.txt`, `p4-wp5c.txt`) |
|---|---|
| NE1 | established in 41 s, one lane each, the safety number equal |
| NE2 | one conversation, a text each way within 0.6 s |
| NE3 | the text sent while Bob was locked arrives once, 25 s after the unlock |
| NE4 | restart: running without a request, the old cursor `reset`, a text each way within 25.2 s |
| NE5 | both exit 0, the stand's routers up, no panic |
| NE6 | first E3 24.6 s after the unlock, the text 0.5 s after it, once; one `HELLO`, no retry |
| NE7 | first E3 38.6 s after the start, both texts 0.0 s after it, once |

RD1 … RD9 (383 s), TS1 … TS22 (717 s; TS13 `a7_to_bob=0`) and SD1 … SD11
(1 176 s) PASS in the same run.

## WP6 — Two routers end to end (`crates/inimd`)

Design: [p4-end-to-end.md](p4-end-to-end.md). Criteria:
[p4-test-matrix.md](p4-test-matrix.md), WP6.

### Patches 6a and 6b

**Status: complete.** Implemented 2026-12-25 on `51dd91f` (Phase 5 patch
P5.2b); runs of record on `99a5009`, both at the first attempt: [51731325096](https://github.com/kidulinim/inim/actions/runs/51731325096)
(`build-core`: C1 … C9, 433 tests; P1 … P17, every stand at its first
attempt) and [51731325288](https://github.com/kidulinim/inim/actions/runs/51731325288)
(`real-net`). They close AC-P4-D07 and with it Phase 4.

What changed: `inimd --lane-keys N` (test networks only);
`crates/inimd/tests/e2e_full.rs` and `real_net.rs` on a shared
`e2e_support`; part `wp6` of `p4-stand.sh`, in the job's part 3; P17;
`crates/ci/wp6-audit.py`, `real-net.sh`, `log-words.py`,
`publish-evidence.sh`; `.github/workflows/real-net.yml`. The line of
`STATUS.md` for `p4` says again how the stand ended. No change in the node,
the transport, the wire format or the fork; no migration.

**Local runs of 6a** (two cores). The rows as they were first (without WE9,
WE11, WE13, WA5) passed three times on `a25ffa6`, twice as root, once as an
ordinary user with `sudo`, as on the runner. All eighteen rows passed
twice on `51dd91f`, the second time through `p4-stand.sh` as in CI.

| Row | Local result |
|---|---|
| WE2 | request at Alice after 15–28 s; `established` 7–27 s after her yes |
| WE3 | the key replaced 4–25 s after WE2 |
| WE4 | three waiting after 15–21 s; Carol `established` 7–22 s after the yes |
| WE5 | the blocked request dropped after 15–21 s |
| WE7 | a new router within 1 s; the first texts 15–22 s after it |
| WE8, WE9 | the text taken before the kill arrives 6–33 s after the new start, once |
| WE10 | `router_confirmed` in 25–27 s |
| WE11 | both back 199 and 218 s after the start, most of it the wait for the acknowledgement of Carol's yes ([design](p4-end-to-end.md) §3); the four former ones refused |
| WE13 | 87 things looked for in 12 logs of 4.4 MB: nothing found |
| WA1 … WA5 | about 8 000 calls in five traces, every line accounted for; 0 violations; 37–39 LeaseSets at each floodfill, all of type 5; 26 I2CP connections, 15 with datagrams, none before a lookup |

**WE11 on `a25ffa6`**, before P5.2b: Bob came back, Carol did not in twelve
minutes (her old access was revoked once more after the restart and took the
new key with it), and the former conversations still took texts. It is the
fault the second expert found and P5.2b corrects; the row shows it through
the whole program.

**Faults made on purpose**, in two builds: no rotation, the blocklist not
asked, `--lane-keys` without effect, a UDP socket and a second program at the
start of the node; then a contact resolved once taken for resolved on every
later connection, and what is sent written to the log. WE3, WE5, WE6, WA2,
WA5 and WE13 fail, every other row passes but WE11, which failed on `a25ffa6`
anyway. (The second program made no network call and WA1 did not see it; now
it counts every program that was started.) The audit's own selftest makes
more than twenty faults in a small trace.

P17 refuses each of ten spoiled outputs: no output at all, a row missing,
failed or out of order, a red test, a red audit, a violation shown, a failed
selftest, a router left over, a stand that did not start.

**6b, rehearsed on the stand** in place of the real network, so that a first
run finds faults of the network and not of the test: every step, midnight's
with the hour moved; Java floodfills the stand has none of. And with the
regular image and no network at all: the run ends by itself with RN1 `no`,
and the reduced log says why (`Reseed: … Host not found`). The record's
search for addresses first took the paths of Rust modules for IPv6
(`core::core`); it knows them now.

### The real network — first run

Run [51731325288](https://github.com/kidulinim/inim/actions/runs/51731325288), 2026-12-25
from 05:30 UTC, 75 minutes on a runner that had never been in the network
before. It is one run: numbers for orientation, the scheduled ones follow.

| Step | Result |
|---|---|
| RN1 | from nothing to a LeaseSet the router verified: 50 s and 66 s (router ready after 10 s) |
| RN2 | invitation imported → contact and conversation: 156 s; the key replaced after 186 s |
| RN6 | 20 texts, ten each way, a pair every half minute: none lost, none twice; median 0.5 s, nine of ten within 0.8 s, the slowest 21 s |
| RN7 | a request through a public link: seen after 110 s; contact 37 s after the yes |
| RN8 | a person found by npub: the request placed after 296 s, seen after 298 s; contact **841 s after the yes** |
| RN10 | a revocation confirmed by the router after 29 s |
| RN4, RN11 | records dated ahead, 18: found after a minute 5, 6, 6 of 6 (one, three, seven days ahead), after an hour 5, 6, 5 of 6 |
| RN5 | 8 records each, after 20 s: all found, of 82 entries and of 16, on i2pd's floodfills and on Java's; median 13 and 16 s, 14 and 13 s. Of keys nobody used none was found |
| RN12 | everybody stopped with exit code 0; no router restarted, no node counted a failed step |

**D5 stands.** A LeaseSet of 82 entries is found as often and as fast as one
of 16. No reason to go back to the owner.

**D11.** Records put days ahead are there after an hour nearly as often as
after a minute. What is left a day later (RN3) and the hour around midnight
(RN9) need the evening: the scheduled runs.

**To follow: RN8's 14 minutes.** After the yes the request of the one found
went out nine times (`enroll_retry` 13, of which five belong to RN7), each time
accepted by the router, and only the last one was answered. The same step by a
link took 37 s, by an invitation at most 156 s. A LeaseSet lives ten minutes: it
looks as if the first ones went to a lease whose tunnel was gone, and the
router asked for a newer LeaseSet only when that one ended. Nothing was lost.
The next runs show whether it is the rule.

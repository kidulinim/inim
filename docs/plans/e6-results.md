# E-6 results — Encrypted LeaseSet capacity and padding

**Verdict: PASSED.** Every criterion passes; the CI run of record is below.

- **Criteria:** [`e6-test-matrix.md`](e6-test-matrix.md), fixed before the
  first run, not revised.
- **Lane:** L2 stand. No router change in this branch. The router findings
  below go to the L1 queue as one proposal patch.

## Answer — the capacity (spec §7.5, App. C E-6)

An Encrypted LeaseSet2 of an INIM Destination (EdDSA identity with a key
certificate, 391 bytes; one ECIES-X25519 key section; DH client auth; no
offline keys) is

**`LS = 711 + 40·T` bytes, T = client entries (incl. the self entry) + leases.**

Each further key section adds 36 bytes (X25519, also the size the ML-KEM
hybrid types put in a LeaseSet), offline keys add 102. Generally
`T_max = floor((limit − 711 − 36·k − 102·o) / 40)` for k extra key sections
and o = 1 with offline keys.

| Router version | Largest LS | **T_max** | Verified |
|---|---|---|---|
| Fork as in `main` (2.61.0 + 0001–0010; first measured on 0001–0008) | 4005 bytes (own publish, limit A) | **82** (3991 bytes) | stand, every point flooded and resolved (CI points 4, 16, 32, 64, 82) |
| Fork with the L1 proposal below | 4040 bytes (flooding, limit B) | **83** (4031 bytes) | stand research run R3 (83 flooded and resolved, 84 refused) |
| Any i2pd floodfill, incl. upstream master | 4040 bytes (B) | 83 | T = 84 is not flooded (R2) |

**Per Destination, everything that takes a client-list slot shares
`T_max − 1 − L`**, L = leases in the LeaseSet: contacts, outstanding
invitations (default 8, §6.5) and group-mesh peers (Tier A, §6.6).

| Leases L | Slots (T ≤ 82) | Slots (T ≤ 83) |
|---|---|---|
| 1 | 80 | 81 |
| 2 | 79 | 80 |
| 3 | 78 | 79 |
| 5 | 76 | 77 |
| 7 | 74 | 75 |

The router offers up to `inbound.quantity + 2` leases (backup tunnels, max
16; i2pd's default quantity 5 → 7). Under ADR-018 the core builds the
LeaseSet, so it chooses L. Recommendation for the core (F-3, Phase 4):

- a hard cap **T ≤ 82** whatever the router version (it holds on pinned and
  patched routers alike), and a fixed lease maximum L_max (for example 3),
  so the slot budget is a constant: 82 − 1 − L_max;
- beyond that, more Destinations ("lanes", §7.5, through an ADR), never a
  larger LeaseSet.

## Padding (F-3) — proposal

Pad the **total T** (client entries + leases), not the client list alone:
a dummy entry and a lease both cost 40 bytes, so the LeaseSet size then
shows only the bucket, not the contact count or the lease count.

`B` = smallest bucket ≥ 1 + clients + L; dummies = B − (1 + clients + L).

| Bucket B | LS bytes | Contacts with L = 2 | Tunnel messages per lookup reply (computed) |
|---|---|---|---|
| 16 | 1351 | ≤ 13 | 2 |
| 32 | 1991 | ≤ 29 | 3 |
| 64 | 3271 | ≤ 61 | 4 |
| 82 | 3991 | ≤ 79 | 5 |

Tunnel messages: a tunnel message carries at most 1003 bytes
(`TUNNEL_DATA_MAX_PAYLOAD_SIZE`), about 996 after fragment headers; the
reply is the LeaseSet plus about 350 bytes of DatabaseStore, garlic and I2NP
headers (assumed, not measured). The same size goes out at every publish.

Trade-off for the owner / F-3: four buckets {16, 32, 64, 82} cost little for
small contact lists and reveal the contact count only to within a bucket.
A single bucket (always 82) reveals nothing, at 3991 bytes and about 5
tunnel messages per publish and per lookup for every user. Who sees the
size: the floodfills storing the LeaseSet, and anyone holding the b33
address (current and former contacts).

Dummy entries: the entry for a random 32-byte public key. With DH client
auth every build uses a fresh ephemeral key, so all entries, real and
dummy, change at every publish; a dummy cannot be told from a real one and
cannot be linked across versions. The stand used exactly this (no
difference visible to floodfills or to the client).

## Limits found in the code, and what the runs showed

| # | Where | Limit on LS bytes | Beyond it | Shown by |
|---|---|---|---|---|
| A | own publish, `CreateDatabaseStoreMsg (LocalLeaseSet, token, tunnel)`: 4096-byte short I2NP buffer, no size check (pinned) | 4005 within `maxLen`, 4037 within the array | heap overflow in the publishing router | R1: AddressSanitizer heap-buffer-overflow WRITE of 4071 bytes in `CreateDatabaseStoreMsg` ← `LeaseSetDestination::Publish`, 4232-byte `I2NPMessageBuffer<4096>`, at T = 84; srv aborted |
| B | floodfill flooding, `NetDb::HandleDatabaseStoreMsg` | 4040 | stored on the one floodfill it was sent to, not flooded | R2: T = 84 on 1 of 2 floodfills; the other logs `NetDb: Database store message is too long 4126` |
| C | floodfill lookup reply, `CreateDatabaseStoreMsg (storeHash, LeaseSet)`: short buffer, no size check (pinned) | 4041 within `maxLen`, 4073 within the array | heap overflow in the answering floodfill | unit test D1: on the pinned library `len > maxLen` for 4071 bytes |
| D | `MAX_LS_BUFFER_SIZE` | 4096 | refused | code |
| E | Java I2P floodfills, `EncryptedLeaseSet.MAX_ENCRYPTED_SIZE` | 4204 | refused | code |
| F | stock I2CP `CreateLeaseSet2` handler | LS + 37 ≤ 4096 | logs `LeaseSet: Buffer is too long`, no other effect (T = 84 was still accepted in R1, R2) | R1–R3: `LeaseSet: Buffer is too long 4108` |

Upstream fixed A and C on 2026-11-30 (`117364a0`, "size DatabaseStore
message to leaseset length", by a contributor; no issue, ChangeLog entry or
advisory mentions an overflow). As of 2026-12-09 the fix is in upstream
master (branch `openssl`) only, **in no release**: 2.61.0, 3.0.0
(2026-10-20) and 3.0.0.1 (2026-10-22) all have A and C. B binds on every
i2pd version, so T ≤ 83 is the network limit for this format. Routers on
the network (every release up to 3.0.0.1) still have C; a LeaseSet of more
than 4073 bytes reaches such a floodfill only by a direct store (it is not
flooded). INIM must never
build one: the cap above and the F-12 cap below both prevent it.

## Router findings → L1 proposal (patch `0011`, branch `l1/e6-limits-proposal`)

**Landed as `0011`,** run [48384100104](https://github.com/kidulinim/inim/actions/runs/48384100104) (`success`, 11 patches, `test-leaseset-limits: all checks passed` in both builds, V1–V8 ok, 24/24 modes PASS, `e6_largest_verified_T=82 ls_len=3991`): merged into `main` (`e26f605`). F-9 moves to `0012`.

Patch `E-6: LeaseSet size limits (DatabaseStore sizing, VerifySignature,
F-12 cap)` on top of `0001–0010` (F-9 moves to `0012`; the main reviewer
decides), with the unit test `test-leaseset-limits`:

1. **DatabaseStore sizing** — upstream `117364a0`, both variants (in no
   release yet; the backport stays until the fork moves to a release that
   has it).
2. **`LeaseSet2::VerifySignature` writes before the buffer.** It writes the
   store type into `buf[-1]`, verifies, and restores the byte, assuming buf
   lies inside a DatabaseStore message. On the I2CP path buf is the start of
   a heap allocation (`ls.GetBuffer ()`), so every Encrypted LeaseSet2 from
   an I2CP client — stock path and F-12 — reads and writes one byte before
   it. Shown by: the existing `test-i2cp-els` built with AddressSanitizer
   against the pinned `LeaseSet.cpp`: heap-buffer-overflow 1 byte before an
   831-byte region, in `VerifySignature` ← `ReadFromBufferEncrypted` ←
   `LocalEncryptedLeaseSet2` (its L1); and `test-leaseset-limits` G1 on the
   pinned library: SIGSEGV with the LeaseSet right after an inaccessible
   page. With memory tagging (Arm MTE, recent Android devices) or a
   guard-page allocator this is a crash of the router. **Upstream master
   has the same code; not reported upstream yet** (owner's decision). The
   fix verifies over a copy `[store type][buf, signatureOffset)`.
3. **F-12 cap:** an Encrypted LeaseSet2 over 4040 bytes is refused like any
   invalid LeaseSet (logged, not published; a republish keeps the previous
   version), instead of being published and not flooded.

Proposal evidence (AddressSanitizer builds with `-DINIM_TEST_HOOKS`: first
`0001–0008` + this patch, 2026-12-08; then `0001–0010` + this patch as
`0011`, 2026-12-09):

| Run | Result |
|---|---|
| All fork unit tests (`test-keyring-revocation`, `test-keyring-preload`, `test-allowlist`, `test-i2cp-els`, `test-cbor`, `test-control`, `test-i2cp-unix`, `test-leaseset-limits`; on `0001–0010` also `test-events`) | all pass, 0 AddressSanitizer reports (on `0001–0010`: `test-control` aborts now and then at C7, with and without this patch alike — 1 of 15 each under CPU load, see the note below) |
| `test-leaseset-limits` on the pinned library (no patch) | G1 SIGSEGV; without G: F2 fails (4071 bytes accepted); without G and F: D1 fails (`len > maxLen`) |
| R3 `E6_POINTS="82 83 84" e1-run.sh e6` | T = 82, 83: flooded 2/2, resolved; T = 84: `I2CP: F-12: Encrypted LeaseSet2 refused, not published: 4071 bytes, more than i2pd floodfills flood (4040)`; 0 AddressSanitizer reports. Mode FAIL by design (T = 84) |
| R4 `e1-run.sh e6` (CI points) | PASS, all criteria, 0 AddressSanitizer reports in the four router logs (on both bases) |
| R3′ on `0001–0010` + `0011` | T = 82, 83 flooded 2/2 and resolved; T = 84 refused by F-12 (4071 bytes); 0 AddressSanitizer reports; mode FAIL by design |

After the patch lands, the CI points stay as they are (criterion 5 is
T = 82, the core's cap).

Note, not part of E-6: `test-control` C7 (F-8) connects with a wrong uid
and then asserts that writing `hello` succeeds; the server may close first,
and the write then fails (EPIPE). A race in the test, seen only under
AddressSanitizer or CPU load; the CI builds pass. Fix for L1: in C7, send
without asserting and check only that the connection closes without data.

## Evidence of record

`a470b4f` is the code commit as delivered (rebased on `main` `308c6f8`,
after E-4, F-5 and `0010`). Applied with `git am` its id changes; its tree is
`5102319cc933258b01897175b18ea3ffe261eb80`.

| Run | Code | Result |
|---|---|---|
| CI [48338477670](https://github.com/kidulinim/inim/actions/runs/48338477670) (run of record) | `28e0354f8cad5af66224b4a3e82b93bcfcf88da5` | `success`. **24/24 modes PASS**, V1–V8 ok. `build` 7 min, `e1` 110 min (2026-12-09). Mode `e6`: all criteria, `e6_largest_verified_T=82 ls_len=3991`. Evidence: `runs/28e0354f8cad5af66224b4a3e82b93bcfcf88da5/e1/48338477670-1/e6-20261209T173008Z/` |
| Local, first run (2026-12-08, 13:57–14:02 UTC) | scripts before the commit (same criteria) | PASS: all criteria OK, V7 OK, secret scan clean, 1 stand attempt |
| Local, fresh checkout of `74c5d08` (2026-12-08, 14:32–14:54 UTC) | `74c5d08`, clean tree | selftest ALL PASS (142); `case1` and `e4` PASS (regression of the shared stand files); **`e6` PASS**: all criteria OK, V7 OK, secret scan clean, 4 min 15 s, 1 stand attempt; LS sizes and 2/2 floodfill stores as in the first run, resolve 4–35 ms. V7/V8 checked locally on this run dir (`PUSH=0`, empty `build.log`, V1–V6 not meaningful): ok; without the `OK(e6): 5:` line V8 fails |
| Local, fresh checkout of `a470b4f` on `main` `308c6f8` (2026-12-09, 14:32–14:47 UTC; router `0001–0010`, hooks build) | `a470b4f`, clean tree | selftest ALL PASS (156); `case1`, `ev1`, `ev2` PASS (regression of the shared stand files and the merged case lists); **`e6` PASS**: all criteria OK, V7 OK, no secret variants, 4 min 25 s, 1 stand attempt; LS 871/1351/1991/3271/3991 bytes, 2/2 floodfill stores, republish → store 16–20 s, resolve 3–27 ms |
| Research R1 (ASan, pinned + VerifySignature fix only, `E6_POINTS="82 83 84"`) | `74c5d08` scripts | T = 82, 83 OK; T = 84 heap-buffer-overflow in srv (A), srv aborted |
| Research R2 (ASan, + `117364a0`) | same | no AddressSanitizer report; T = 84 flooded to 1/2 (B); resolve still OK on the 2-floodfill stand |
| Research R3, R4 | see the proposal evidence above | |

The first AddressSanitizer run on the pinned series aborted at S's first
F-12 publish (finding 2), before any point; its report was not kept. The
unit-test reproduction above replaces it. R1 and R2 therefore ran with the
VerifySignature fix applied.

## Level 2 — stand mode `e6`, local runs (times UTC)

| # | Result (first run; the fresh-checkout run is the same picture) |
|---|---|
| 0 | No `inim.test.*` in `srv`'s or `cli`'s config |
| C0 | `srv.log`: 9 F-12 accept lines (10 in the fresh-checkout run), all S's store hash; 0 refused, 0 unreadable inner layer |
| 1 | LS = 871, 1351, 1991, 3271, 3991 bytes at T = 4, 16, 32, 64, 82; 2 leases each |
| 2 | Every version accepted by F-12 and stored on 2/2 floodfills; republish → first floodfill store 20–21 s |
| 3 | Every version: `keyring.remove` (cache evicted) + `keyring.set` with k_T → `ok`; resolve → `result=0`, identity of `srv.keys`, 4–39 ms |
| 4 | No `too long` / `Too many clients` line in any router log |
| 5 | `e6_largest_verified_T=82 ls_len=3991` |
| V7 | `srv_store_hash` = the first F-12 accept line |

k_T is listed only in the version of point T, and the key ring entry is
removed (evicting the cached LeaseSet) before each resolve, so each
`result=0` proves the client fetched that very version from a floodfill and
decrypted it with k_T.

Observation (not a criterion): the 20 s between republish and floodfill
store is i2pd's `PUBLISH_MIN_INTERVAL` (`Destination.cpp`): a LeaseSet
submitted within 20 s of the previous submission waits 20 s. Republishes
reach the network at most once per 20 s; this adds up to 20 s to the time
to effect of a revoke by republish (E-5, F-2).

## Not shown by E-6

- Offline keys and more key sections: covered by the formula, not run.
- Lookup cost on the real network: computed above, not measured.
- Java I2P floodfills (E): from the code; the stand has i2pd only (E-9
  covers interop).
- The core's padding itself (F-3, Phase 4).

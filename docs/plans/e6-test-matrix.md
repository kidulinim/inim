# E-6 test matrix — Encrypted LeaseSet capacity and padding

Criteria are fixed before the first run and not revised after it (same rule as
E-1, E-2, E-4, F-4, ADR-018 and F-8). Written on 2026-12-08 together with the
code that checks them, before the first stand run.

- **Spec:** v0.11, Appendix C E-6 ("Maximum client entries per Encrypted
  LeaseSet; padding behavior — capacity published"); §7.5; App. A F-3 and
  ADR-018 C-2 (the core pads the client list to size buckets). One criterion
  in the register: AC-P1-E06. F-3 (AC-P1-F03) takes its bucket sizes from
  here.
- **Results:** [`e6-results.md`](e6-results.md).
- **Lane:** L2 stand. No router change in this branch. The router-side
  findings (below) go to the L1 queue as a proposal.

## What limits the size (from the code, before the run)

An Encrypted LeaseSet2 (DH client auth, RedDSA blinding, no offline keys)
of an INIM Destination (EdDSA identity with a key certificate, 391 bytes; one
ECIES-X25519 key section) is

**`LS = 711 + 40·T` bytes, T = client entries (incl. the self entry) + leases.**

Each client entry and each lease is 40 bytes. Each further key section adds
`4 + key length` bytes (36 for an X25519 key, which is also what the ML-KEM
hybrid types 5–7 put in a LeaseSet), offline keys add `6 + 32 + 64`. The
formula was checked against `e1-keyhelper build-els` for L = 1, 2, 5, 16 and
2–51 entries (exact).

Limits on the pinned i2pd 2.61.0 (+ fork):

| # | Where | Limit on LS bytes | Beyond it |
|---|---|---|---|
| A | own publish, `CreateDatabaseStoreMsg(LocalLeaseSet, token, tunnel)`: a 4096-byte short I2NP buffer (array 4128), payload at offset 18, 37 + 36 header bytes, no size check | ≤ 4005 within `maxLen`; ≤ 4037 within the array | > 4037: **heap overflow in the publishing router** |
| B | floodfill flooding (`NetDb::HandleDatabaseStoreMsg`, checks `len < maxLen`) | ≤ 4040 | not flooded: `NetDb: Database store message is too long` |
| C | floodfill lookup reply, `CreateDatabaseStoreMsg(storeHash, LeaseSet)`: short buffer, no size check | ≤ 4041 within `maxLen`; ≤ 4073 within the array | > 4073: heap overflow in the **answering floodfill** |
| D | `MAX_LS_BUFFER_SIZE` (floodfill store, client lookup, F-12 parse) | ≤ 4096 | refused |
| E | Java I2P floodfills, `EncryptedLeaseSet.MAX_ENCRYPTED_SIZE` (outer ciphertext ≤ 4096) | ≤ 4204 | refused |

Upstream i2pd fixed A and C on 2026-11-30 (commit `117364a0`, "size
DatabaseStore message to leaseset length"), after the pinned 2.61.0. B is
unchanged upstream. Routers on the network run older i2pd, so B and C bind
for every INIM LeaseSet whatever the fork does.

In T for INIM's format: T ≤ 82 (3991 bytes) is inside every limit. T = 83
(4031) passes B–E but exceeds `maxLen` in A on the pinned fork. T = 84
(4071) is not flooded (B) and overflows the publishing router (A). T = 85
(4111) is refused (D).

**Expected capacity on the pinned fork: T ≤ 82.** With `117364a0` in the
fork: T ≤ 83.

## Stand

| | srv | cli |
|---|---|---|
| Destination | **S** = `srv.keys`, I2CP owner session (ADR-018), `inim.requireClientAuthLeaseSet=true` | client session **A** (unpublished LS2), as in `e2` |
| Encrypted LeaseSet | republished once per point with T = entries + **2 leases** (the stand-in core keeps the first 2 leases of each RequestVariableLeaseSet, so T is exact) | — |
| Key ring | — | over `cli`'s control channel: one entry for S, replaced at every point |

Points (CI): **T = 4, 16, 32, 64, 82**. At each point S's client list is:
the self entry, **one real credential k_T used only at that point**, and
T − 4 dummy entries (X25519 public keys of random bytes; to the router and
to floodfills an entry is 40 random-looking bytes either way). Because k_T
appears only in that point's LeaseSet, a successful resolve with k_T proves
the client fetched and decrypted that very version from the floodfill.

I2CP and the control channel on Unix sockets only. No `inim.test.*` option.

## Criteria — stand mode `e6`

| # | Criterion |
|---|---|
| 0 | No `inim.test.*` option in `srv`'s or `cli`'s config. |
| C0 | S's LeaseSets are accepted by F-12: every F-12 accept line in `srv.log` has S's store hash for its UTC day; no F-12 refusal, no unreadable inner layer. |
| 1 | At every point the LeaseSet the owner handed over is exactly `711 + 40·T` bytes, with exactly 2 leases. |
| 2 | At every point: F-12 accepts the republished version (accept line with its `published`); after that, both floodfills log a store of S's store hash (`Store request: LeaseSet2 of type 5 for <hash>`) within 60 s. |
| 3 | At every point: `keyring.remove` (evicts the cached LeaseSet) and `keyring.set` with k_T over the control channel → `ok`; resolve of S's b33 → `result=0`, identity of `srv.keys`. |
| 4 | Whole run, all four router logs: no `Database store message is too long`, no `Buffer is too long`, no `Too many clients`. |
| 5 | Largest point verified end to end: T = 82, LS 3991 bytes. |

A timeout (no HostReply, no accept line, no floodfill store) is a FAIL.

Observations recorded, not criteria: resolve time per point; publish delay
per point (republish → first floodfill store).

## Research runs (local, not in CI)

The over-limit points are not in the CI mode: T = 84 overflows the heap of
the publishing router on the pinned fork. They run locally only:

- `E6_POINTS="82 83 84" e1-run.sh e6` on routers built with
  AddressSanitizer: expected an ASan heap-buffer-overflow report in `srv`
  at T = 84 (A), nothing at 82 and 83.
- The same with `117364a0` applied to the ASan build: expected no ASan
  report at any point; at T = 84 the floodfills do not flood
  (`Database store message is too long`, B).

These runs are evidence for the L1 proposal, recorded in the results; the
mode then reports FAIL by design.

## Run-level

- V7: like the ADR-018 modes (`srv_store_hash` = first F-12 accept line).
- V8: one `e6-<time>/` run dir, `e6.txt` with `OK(e6): 0:`, `C0:`, `1:` …
  `5:` and `OK(V7)`, `PASS (scenario expectations`, no FAIL line, no key
  material.
- Secret scan: as for every mode, plus S's LeaseSet key and the five k_T.
- Duration about 7 min. CI suite: 24 modes (23 + `e6`), about 110 min (the 23
  modes took 103 min in run 48239812765), within the 150 min job timeout.

## Out of scope

- Bucket choice: a proposal with its cost goes into the results; F-3 (core,
  Phase 4) decides.
- Offline keys and more key sections: covered by the formula, not run.
- Lookup cost on the real network (fragments per reply): computed, not
  measured.

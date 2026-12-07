# E-2 test matrix — key ring with ≥ 20 remote Destinations on one session

Criteria are fixed before the first run and not revised after it (same rule as
E-1, F-4, ADR-018 and F-8). Written on 2026-12-08 together with the code that
checks them, before the first stand run.

- **Spec:** v0.11, Appendix C E-2 ("Key ring (F-1) with ≥ 20 remote
  Destinations on one session — correct key per peer"); §15.1 "Key ring with
  N peers — correct credential per peer, no cross-use". One criterion in the
  register: AC-P1-E02.
- **Results:** [`e2-results.md`](e2-results.md).
- **Lane:** L2 stand. No router change: patches `0001`–`0008` as in `main`.

## What is tested

The F-1 key ring of **one** I2CP session on `cli` holding the credentials of
24 Secret Destinations at once, set at run time over `cli`'s control channel
(F-8, `keyring.set` / `keyring.remove`). This is the product path: no
key-ring preload, no test hook, I2CP and the control channel on Unix sockets
only.

Each remote Destination ("peer") is an I2CP owner session on `srv` that builds
its own Encrypted LeaseSet2 with per-client DH auth (ADR-018,
`e1-keyhelper build-els` as the stand-in core). **Each peer's LeaseSet lists
only its own client credential** (plus its F-12 self entry). So a resolve can
succeed only if the router decrypts with exactly that peer's key; a cross-used
key cannot open it.

| Peer | Keys file | Role |
|---|---|---|
| 00 | `srv.keys` | keyed; also the V7 identity (its F-12 accept line is the first in `srv.log`) |
| 01, 02 | `e2-peer-01/02.keys` | keyed, then **swapped**: the entry under 01's blinded identity holds 02's credential and vice versa |
| 03 … 22 | `e2-peer-NN.keys` | keyed |
| 23 | `e2-peer-23.keys` | keyed, then **removed** (`keyring.remove`) before the first resolve |
| 24 | `e2-peer-24.keys` | **unkeyed**: never in the ring. Its LeaseSet lists **peer 00's** credential, which the ring holds under peer 00 |

The swap and the unkeyed peer are the cross-use traps. A router that picked a
key by anything other than the requested blinded identity, or tried other ring
entries after a miss, would open 01, 02 or 24.

Stand-only settings, not under test: each owner session uses
`inbound/outbound.quantity = 2` and `inbound/outbound.length = 1`, so 25
Destinations fit on the four-router loopback network. The client session keeps
the defaults.

## Sequence

1. Start owner 00, wait for its F-12 accept line; then start owners 01…24.
2. Gate: all 25 LeaseSets accepted and on every floodfill (C0).
3. Client session A on `cli` (Unix socket), control channel `hello`.
4. Resolve peer 00 with an empty ring (criterion 1).
5. `keyring.set` for peers 00…23 (criterion 2).
6. `keyring.remove` 23; `keyring.set` 01 ← credential of 02, 02 ← credential of 01.
7. Round 1: resolve all 25 peers in order 00…24 (criteria 3–6).
8. Restore: `keyring.set` 01, 02, 23 with their own credentials; resolve them (criterion 7).
9. Send `e2-ping-NN` to each of the 24 keyed peers (criterion 9).
10. `status` (criterion 10).

Every resolve is a HostLookup of the peer's b33 on session A, matched to its
HostReply by request id. Its **log slice** is the part of `cli.log` written
from just before the HostLookup until the expected reason line appears
(≤ 10 s after the reply), or 1 s after the reply when no line is expected.

## Criteria — stand mode `e2`

| # | Criterion |
|---|---|
| 0 | No `inim.test.*` option in `srv`'s or `cli`'s config (no preload, no hook). |
| C0 | 25 owner sessions on `srv`. Every F-12 accept line in `srv.log` has the store hash of one of the 25 keys files for the UTC day of its `published`. All 25 are covered. No F-12 refusal and no `Couldn't extract inner layer`. Before the first resolve, each of the 25 store hashes is on every floodfill (`Store request: LeaseSet2 of type 5 for <hash>`). |
| 1 | Before any key: resolve peer 00 → `result=1`; its slice has `no key ring entry for <B00>`. |
| 2 | 24 × `keyring.set` (dest = session A, blinded = the peer's blinded identity, key = its credential, static = [its LeaseSet key]) → `ok`. `cli.log` has `Key ring entry set for <B_i>` for each of the 24. The number of `InimControl: keyring.set for <session A>.b32.i2p -> ok` lines equals the number of `ok` answers the probe got (24 + 2 swap + 3 restore = 29). |
| 3 | Round 1, the 21 peers with their own credential (00, 03…22) → `result=0`, identity = SHA-256 of their own keys file's identity. |
| 4 | Swapped 01 and 02 → `result=1`. Each slice has `Client cookie DH not found` (a key was used and did not open the LeaseSet) and no `no key ring entry for <self>`. |
| 5 | Removed 23: `keyring.remove` → `ok`, `removed=true`; `cli.log` has `Key ring entry removed for <B23>`. Round 1 resolve → `result=1`; its slice has `no key ring entry for <B23>`. |
| 6 | Unkeyed 24 → `result=1`; its slice has `no key ring entry for <B24>`. Peer 00's credential was in the ring the whole time. |
| 7 | Restore: 01, 02, 23 → `result=0`, each its own identity. Over the run, the 24 keyed peers resolved to 24 distinct identities, each its own keys file. |
| 8 | Whole `cli.log`: the blinded identities named in `no key ring entry for` lines are exactly {B00, B23, B24}. |
| 9 | `e2-ping-NN` sent to each of the 24 keyed peers: each owner NN receives its own label within 60 s, and no owner receives another peer's label. |
| 10 | `status` on session A → `ok`, `ready=true`. |

`result=1` means a HostReply with result 1. A timeout (no HostReply) is a FAIL
for every criterion, never a fail-closed pass.

## Run-level

- V7: `e2` binds `srv.log` like the ADR-018 modes: `srv_store_hash` (from
  `srv.keys` and the day of the first F-12 accept line) = the store hash of
  the first F-12 accept line of the same run's `srv.log`. Owner 00 starts
  alone and is accepted before the others start, so that line is its own.
- V8: one `e2-<time>/` run dir, `e2.txt` with the `OK(e2): 0:` … `OK(e2): 10:`,
  `OK(e2): C0:` and `OK(V7)` markers, `PASS (scenario expectations`, no FAIL
  line, no key material.
- The secret scan covers the 25 keys files, the 25 client credentials and the
  25 owner LeaseSet keys.
- CI: one run of record with all modes, 20 = 19 existing + `e2`.

## Out of scope

- Product-level "Key ring with N peers" through the Rust core (Phase 4, AC-T-*).
- Run-time revoke timing (E-5, after F-5).
- Padding / capacity of the client list (E-6).

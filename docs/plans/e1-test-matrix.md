# E-1 test matrix — Secret LeaseSet with DH authorization

Criteria for experiment E-1 (spec v0.11, Appendix C). Results: [`e1-results.md`](e1-results.md).
The criteria were fixed before the runs they judge and are not revised after a run.

## Setup

- Pinned i2pd 2.61.0 + `i2pd-fork/patches` built with `-DINIM_TEST_HOOKS`.
- Loopback test network: two floodfills, a server router (`srv`) and a client
  router (`cli`), separate processes, data dirs and keys.
- `srv` owns a Secret Destination: Encrypted LeaseSet (type 5) with per-client
  DH authorization (stock i2pd server tunnel). Case 7: type 5 without client auth.
- `cli` runs an I2CP session (Python probe). It resolves `srv`'s b33 address with
  F-11 (`HostLookup`, blinded) using its F-1 key ring, filled by the test-only
  preload file (`inim.test.keyring`). Live key removal uses the test-only trigger
  file (`inim.test.keyremove`) — see [`e1-test-hook-design.md`](e1-test-hook-design.md).

## Process rules (all cases)

1. **Absence needs a positive marker.** "Line X is absent" counts only together
   with positive evidence that the checked code path ran (a counter, a
   byte-identical file, a marker line). Otherwise the check is not evaluated = FAIL.
2. **Planted fixtures are verified as used** (keys, files).
3. **Identity.** A resolve passes only if sha256 of the returned identity equals
   the server Destination ident derived from `srv.keys` (never from `mapping.txt`,
   which holds the router identity).
4. **Windows** use log timestamps (1 s resolution); a window that overlaps the
   next step is not evaluated = FAIL.
5. **No secrets** in any log or evidence file (scanner over keys and key-ring
   values in all encodings).
6. Each case is recorded independently; no aggregate PASS while a case fails.

## Cases and modes

| Case | Mode | Scenario |
|---|---|---|
| 1 | `case1` | right key: resolve, identity match |
| 1 | `case1b` | right key: resolve + send, srv-side receipt |
| 2 | `case2` | wrong key (valid format) |
| 3 | `case3` | no key ring entry |
| 4 | `case4`, `case4nc` | key removed after an established two-way session; `nc` = same run without removal |
| 5 | `case5`, `case5nc` | key removed while a LeaseSet is cached; `nc` = without removal |
| 6 | `case6` | cached LeaseSet expires; the router looks it up again itself, and a re-resolve does |
| 7 | `case7` | srv publishes an Encrypted LeaseSet without per-client auth |

## Criteria

### Case 1 — right key

- `HostReply result=0`; identity == srv (rule 3).
- `case1b`: srv-side receipt within `[t_send .. t_send+15 s]`, no AEAD errors.
- Preload positively used: `TestKeyRingPreload: <path>: 1 entry(ies) registered, 0 rejected`.

### Cases 2 and 3 — wrong key, no key

- `HostReply result=1` (fail closed), no identity returned.
- The reason is in `cli.log`: case 2 — `Client cookie DH not found` /
  `New remote encrypted LeaseSet2 failed`; case 3 — `no key ring entry`
  (decrypt without a key, ADR-019).

### Case 4 — key removed after an established two-way session

1. Before removal: a two-way ECIES-X25519 session exists (the probe opens a
   stream to srv and requires srv's streaming reply), and send1 is received by
   srv within 15 s.
2. srv uses the seeded LeaseSet key: srv's key file is byte-identical to the
   seed AND no `Creating new temporary keys of type 4 for address <srv ident b32>`.
3. After removal: hook line
   `INIM test hook: key removal triggered for <8 chars>, result=removed, ecies_sessions=N->M`
   with N ≥ 1 and M < N (expected `1->0`); `LeaseSet cache evicted`; no receipt
   on srv in the 30 s after removal; re-resolve fails closed (`result=1`,
   `no key ring entry`).
4. `case4nc`: no hook line; delivery after the would-be removal point continues.
5. I2CP MessageStatus 1/4 is recorded, not a criterion (4 = in outbound tunnel).

### Case 5 — key removed while a LeaseSet is cached

1. Cache hit before removal: a second resolve 3 s later causes no
   `DatabaseLookup` for the store hash in `[resolve2 send .. resolve2 reply + 2 s]`
   (window must end before the removal point).

   *Measurement correction, 2026-12-09 — the criterion text is unchanged.*
   The check counted every floodfill lookup of the store hash in the window.
   srv looks up the same store hash to verify its own publication (5 s after
   each publish, then every 100 s), and the floodfill line does not say who
   asked. CI run 48097667452 (commit `636e769`) failed on one such lookup:
   resolve2 was answered from the cache at 16:18:31; srv's verification
   lookup reached ff1 at 16:18:33, with srv's `Published LeaseSet verified` in
   the same second. Across the eight CI runs of case 5 so far, srv's
   verification lookups came every 23–37 s. The window is three one-second
   slots, so about one run in ten could fail this way. Since patch 0010
   (`INIM_TEST_HOOKS` builds) the floodfill line carries the reply path the
   lookup names (`reply tunnel <id> via <gateway>`), and every requester logs
   the same path before sending. A lookup is excluded only when `srv.log` has
   the matching send line (`dblookup_requesters` in `e1-lib.sh`). Lookups
   matched to cli, and lookups that cannot be matched, still count. Added
   with it, under the round-18 rule that a zero must not be an artefact:
   resolve1's own lookup in `[resolve1 send .. resolve1 reply + 2 s]` must be
   attributed to cli, or the case FAILs.
2. After removal: `LeaseSet cache evicted`; a new resolve fails closed
   (`result=1`, `no key ring entry`).
3. `case5nc`: no hook line; the resolve after the would-be removal succeeds.

### Case 6 — LeaseSet expired

**Second edition, 2026-12-24**, fixed before the first CI run with fork patch
`0026` ([f13-netdb.md](f13-netdb.md) §4). The first edition (all runs up to
`d9a89d4`; in this file's history) asked for `NoLeaseSet` (21) on every send
after the expiry until the core resolved again: i2pd then looked the contact
up by its identity hash, under which nothing is stored. Since `0026` the
router looks it up by the hash of the day, as the core does with a
`HostLookup`, so a send after the expiry is delivered. The old rule would now
ask for the fault that `0026` removes. What E-1 is about, the core that
resolves again after an expiry, is still tested, by a second session.

srv stays online (its LeaseSet is renewed on tunnel rotation). Two I2CP
sessions A and B of cli:

1. A and B resolve srv's b33 (`resolve1`, `resolve1b`): `result=0`, identity ==
   srv. A: send1; srv receipt `rx_in_window[send1..+15s] ≥ 1`.
2. Active wait (the probe keeps answering `RequestVariableLeaseSet`) until
   `cli.log` shows `Destination: Remote LeaseSet <srv destination ident, I2P base64> expired`
   **four times**: each session keeps the LeaseSet under two keys, the identity
   hash and the hash of the day. Otherwise the case FAILs: the test condition
   was not created.
3. A: send2 **without** resolving again: `MessageStatus` 4, no 21; srv receipt
   in `[send2 .. +15 s]`; the floodfill logs show a client `DatabaseLookup` for
   the store hash of the day after send2 (`refresh`).
4. B: resolve2 (HostLookup b33): `result=0`, identity == srv. The floodfill logs
   show a client `DatabaseLookup` for the store hash in
   `[resolve2 start .. resolve2 reply + 2 s]`. Then send3: `MessageStatus` 4,
   no 21; srv receipt in `[send3 .. +15 s]`.
5. No `DatabaseLookup` for srv's identity hash at either floodfill in the
   whole run (E-7, finding 3).
6. The store hash is derived for the UTC date of each lookup (`e1-keyhelper
   storehash`, the blinded key rotates at 00:00 UTC). Positive controls: the
   derived hash equals the hash srv published (floodfill `Store request`),
   and resolve1's lookup is visible. A lookup counts as the client's only when
   `cli.log` has the matching send line with the same reply path (patch 0010,
   `dblookup_requesters`; see case 5): srv verifies its own publications by
   the same hash.
7. Marker order send1 < fourth expiry line < send2 < resolve2 start < resolve2 reply <
   send3, each step a bounded forward distance (midnight-safe; an inversion fails).

### Case 7 — LeaseSet without per-client auth

1. Stand gate `type-5=2/2`: srv's Encrypted LeaseSet (without client auth) is on
   both floodfills.
2. `cli.log`: `New remote encrypted LeaseSet2 failed: no per-client auth` — the
   suffix is mandatory; a bare `...failed` is a FAIL.
3. `HostReply result=1`.
4. No `no key ring entry` and no `Can't calculate authCookie` in this run
   (allowed as absence checks because item 2 is the positive marker).

## Runtime

Case 6 takes ~13 min (first edition: ~17–21); the full ten-mode suite ~50 min (CI job `e1`,
timeout 90 min).

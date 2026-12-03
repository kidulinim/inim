# E-1 test matrix — Secret LeaseSet with DH auth (two independent routers)
Status: **cases 2/3 PASS (negative controls) + case 1b PASS (srv-side receipt
verified, local run)**; cases 4-7 **planned, not yet run** (after CI
job e1, per round 10 ordering). Companion to `docs/experiments-phase1.md` E-1.
Results per case in `e1-results.md`.
Separates experiment status from implementation status: the fork patches (F-1,
F-11) are in place, and live evidence for case 1 comes from an actual
loopback run (round 9, `runs/<sha>/e1/`).

## Setup

- Two independent i2pd routers (A and B), built from the pinned base 2.61.0 +
  patch series (`i2pd-fork/patches`), no shared config.
- Each side has an Encrypted LeaseSet (type 5, auth type DH).
- Router A is the "server" (owns the Secret Destination); Router B resolves it
  through F-11 (`HostLookup` case 1, blinded address) with the client key ring (F-1).

## Cases

| # | Client key on B | Expected result | Log check |
|---|---|---|---|
| 1 | Correct per-contact key registered in B's key ring | `HostReply` returns the resolved identity; subsequent `SendMsgTo` works via cached LeaseSet | No key material in the log; entry/lookup lines only name the blinded ident |
| 2 | Wrong key registered (valid format, not the one A issued) | Lookup fails closed: LeaseSet can't be decrypted | Warning mentions lookup/decode only, **no key bytes** |
| 3 | No key registered (empty key ring for that contact) | Fail closed (per ADR-019): no silent legacy fallback once any key-ring entry exists; session key alone must not decrypt | Same as above |
| 4 | Key removed **after** a session was established (revocation of an already established session) | `RemoveKeyRingKey` evicts the cached LeaseSet (under **both** real ident and store hash) **and** terminates the peer's ECIES-ratchet sessions (via its registered static keys); re-resolution fails (fail closed), SendMsgTo cannot reuse the old cached LeaseSet | No key bytes in log; revocation visible by name only |
| 5 | **Cached LeaseSet, then key removed** | After `RemoveKeyRingKey`, `FindLeaseSet(ident)` **and** the by-hash lookup must both miss (the cache is evicted alongside) — not just "no new resolution" but "old cache entry is gone" | Log shows "LeaseSet cache evicted" only if cache keys were tracked |
| 6 | **Expired LeaseSet → re-resolve** | After the peer's LeaseSet expires (or the daily blinded-key rotation passes), `SendMsgTo` per §7.10 re-resolves **via HostLookup (b33)** before sending — a NoLeaseSet error must trigger a fresh HostLookup, not a failed delivery. Verify the core (Rust) re-resolves, not the raw by-hash fallback | No stale-state deliveries; one lookup round per send after expiry |
| 7 | **LeaseSet without per-client auth → rejected** | A peer publishes an Encrypted LeaseSet **without** per-client (client-auth) data. The receiver must **reject** it (spec v0.10 section 0.7: `HasClientAuth ()` is false → log "no per-client auth", LeaseSet is **not** accepted into cache) | Clear error log line naming the case; the LS is not added to `m_RemoteLeaseSets` |

Notes:
- Case 3 also serves as the "no key" slot already referenced by Reviewer 1:
  unauthorized peers must get a refusal, and the log must contain nothing secret
  (spec-cache clear; only ident/b33, never the raw key).
- Case 4 depends on the future F-8 control channel for live key removal; until
  then run it as a restart with the key absent (approximation, documented here).

## Expected results for cases 4 and 5 (round 11, frozen BEFORE patch 0012)

These criteria are fixed now and will not be retrofitted after a first run.
The trigger mechanism is the test-only file watcher (patch 0012, design note
`e1-test-hook-0012-design.md`, approved variant 2 — trigger-file).
Negative control in both cases: the same scenario WITHOUT the trigger file must
NOT evict anything (otherwise the test proves nothing).

### Case 5 (cached LS, then key removed)

1. Before removal — cache-hit proof: a second resolve of the same b33 within the
   window does NOT produce a new DatabaseLookup in `cli.log`, or there is an
   explicit cache-hit line.
2. After removal: `LeaseSet cache evicted` line from `RemoveKeyRingKey` (patch
   0004/0009), and `FindLeaseSet` by ident AND by store hash both miss.
   **amendment до первого прогона (round 12 item 6):** the "miss by ident AND
   by store hash" wording is not directly observable from logs (no log line
   prints per-lookup cache misses for both key spaces). Either (a) hook 0012
   additionally logs the number of evicted cache entries by ident and by hash,
   in which case both counts > 0 becomes the criterion, or (b) if (a) is not
   implemented, the criterion for #2 is only the repeated-resolve outcome of
   #3: fail-closed, `HostReply result=1`, `no key ring entry`. Recorded BEFORE
   the first case-5 run, not revised after.
3. New resolve: fail-closed, `HostReply result=1`, `no key ring entry` in
   `cli.log` — exactly like case 3.

### Case 4 (session established, key removed)

1. Before removal — srv-side receipt, same criterion as case 1b (positive line
   in `[t_send .. t_send+15s]`, no AEAD errors).
2. After removal: NO new receipt on srv in the window after `removal_time`;
   in `cli.log` the cache-evict line AND the hook line
   `INIM test hook: key removal triggered for <8 chars>, result=removed,
   ecies_sessions=N->M` with **N >= 1 and M < N** (expected `1->0`), and in
   `srv.log` **no** line `Creating new temporary keys of type 4 for address
   <srv b32>.b32.i2p` (that line would mean srv did not load the seeded
   static key and generated its own). Both are criteria; the second is
   checked by a function in `e1-lib.sh` with a selftest.

   **Amendment before first run, round 16** (reviewer round 16 item 3).
   Was: `in cli.log the cache-evict line AND ratchet-session termination
   lines`. Replaced because `+ sessions terminated` in `RemoveKeyRingKey` is
   printed whenever static keys are configured in the key ring -- it does not
   prove a live session was found and revoked (`RevokeECIESx25519Session`
   logs nothing). The hook line now reports the destination's ECIES-X25519
   session count before/after removal (patch 0012,
   `reviewer-round15-0012-session-count.patch`): `1->0` proves a live
   session existed and was revoked; `1->1` means the seeded key was not in
   use and case 4 must FAIL. Frozen after this edit: not to be revised after
   the first run. For `case4nc` no hook line must exist (key never removed).
   For case 5 no messages are sent, so `ecies_sessions` is recorded as-is
   and is NOT a criterion.
3. What I2CP returns to the client (MessageStatus 1/4) is recorded as-is but is
   NOT a criterion: code 4 means "in outbound tunnel", not delivery.

### Cases 4/5: procedure corrections after the first run (round 16, reviewer)

The criteria above are unchanged. The first runs (`wip/e1-cases45`, rc=1 for
case 4 and case 5) exposed three defects in the *procedure* -- the criteria
were right, the test did not create the conditions it claims to check:

- **Case 4 never had an established session.** i2pd adds an outbound
  ECIES-X25519 ratchet session to `GarlicDestination::m_ECIESx25519Sessions`
  only when the peer's NewSessionReply arrives
  (`ECIESX25519AEADRatchetSession.cpp`); a one-way RAW message leaves it in
  `NewSessionSent`, so the hook truthfully reported `ecies_sessions=0->0`.
  Fix: before send1 the probe opens a stream to srv's server tunnel (signed
  streaming SYN); srv answers at once, the answer travels as the NSR, and the
  probe requires a streaming message from srv (protocol 6) before it goes on
  (`session_established_time_local=`). For that the probe's LeaseSet must be
  routable: it now carries the router's leases from RequestVariableLeaseSet
  and one stable X25519 key for the whole run (before: 0 leases, new key per
  request -- srv rejected it, "New remote LeaseSet failed").
  `e1-keyhelper build-syn` was broken (non-zero sendStreamID, 4 extra header
  bytes, partial signature) and is rewritten.
- **The seeded srv LeaseSet key was never used.** The seed was planted as
  `destinations/<b33>.4.dat` before stand phase 1; i2pd reads
  `destinations/<srv ident b32>.4.dat`, and srv already created its own random
  key in phase 1. The absence check passed vacuously (it looked for the b33
  address in a line that prints the ident b32). Fix: the seed is planted in
  stand phase 2 under the ident b32 name, and the criterion "srv used the
  seeded key" is now positive: srv's key file is byte-identical to the seed
  (`seeded_ls_key_used`, i2pd rewrites the file only when it creates a key)
  AND no `Creating new temporary keys of type 4 for address <ident b32>`.
- **Case 5 counted the wrong lookups.** Log timestamps have 1 s resolution;
  resolve1's own lookup fell into the window that started at resolve1's reply,
  and the post-removal resolve's lookup fell into its tail. Fix: the probe
  waits 3 s before the second resolve and 3 s before the removal; the window
  is `[resolve2 send .. resolve2 reply + 2 s]` and must end before the
  removal point (an overlap is `not-evaluated` = FAIL).

## Cases 6/7 implementation scope (confirmed BEFORE work starts, round 11 item 4.5)

- **Case 7**: partially confirmed. The "LS without per-client auth" IS produced
  without any router hook -- by srv-tunnels.conf: the same `i2cp.leaseSetType
  = 5` but WITHOUT `i2cp.leaseSetAuthType`/`i2cp.leaseSetClient.dh.*` (server
  side emits an encrypted LS2 with layer1Flags=0). The client's rejection comes
  from patch 0004 (`no per-client auth`), already in place. It is NOT a
  e1-keyhelper matter on the probe side; only assertion code in e1-run.sh is
  new. No patch, no hook required.
- **Case 6**: not entirely a keyhelper matter. What must expire is the SERVER's
  LS as cached by the client (`SendMessage` -> NoLeaseSet -> fresh HostLookup).
  The expiry date of the encrypted LS is bound to the srv tunnel leases
  (~10 min tunnels) and capped at next midnight (`LocalEncryptedLeaseSet2`),
  so a short `expires` in `build-ls2` (session LS of the probe) does NOT drive
  it. Achievable in the harness without any router patch: after case 1 PASS, let the
  srv LS cached by the client expire (tunnel leases ~10 min, capped at next
  midnight), then RESTART the srv router with the SAME `destkeys` (round 12
  item 7) -- NOT stop it: stopping lets floodfill serve `NotFound` for the
  expired LS and the test would prove only fail-closed, not a fresh resolve
  with a NEW LS. After the restart the probe sends again; the expected order:
  `NoLeaseSet` -> fresh `HostLookup` (b33) -> new LS received -> delivery.
  Expected runtime per case-6 run: ~10 minutes (tunnel leases dominate) --
  fixed in the matrix so nobody shortens it into a false FAIL. So: stand
  orchestration in e1-run.sh + probe retry logic, no keyhelper change for the
  expiry itself; keyhelper only helps if we want a custom short-life fixture,
  which we do not need.

Both claims are provisional until run logs verify them (as-is rule).

Authorized connects; unauthorized fails. In addition: no secrets in logs,
fail-closed behavior in per-contact mode (ADR-019), and a repeatable run
artifact (chronological log excerpts of the two routers, minus secrets).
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
3. New resolve: fail-closed, `HostReply result=1`, `no key ring entry` in
   `cli.log` — exactly like case 3.

### Case 4 (session established, key removed)

1. Before removal — srv-side receipt, same criterion as case 1b (positive line
   in `[t_send .. t_send+15s]`, no AEAD errors).
2. After removal: NO new receipt on srv in the window after `removal_time`;
   in `cli.log` the cache-evict line AND ratchet-session termination lines.
3. What I2CP returns to the client (MessageStatus 1/4) is recorded as-is but is
   NOT a criterion: code 4 means "in outbound tunnel", not delivery.

## Pass criteria (from spec Appendix C, E-1)

Authorized connects; unauthorized fails. In addition: no secrets in logs,
fail-closed behavior in per-contact mode (ADR-019), and a repeatable run
artifact (chronological log excerpts of the two routers, minus secrets).
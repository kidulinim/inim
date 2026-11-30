# E-1 test matrix — Secret LeaseSet with DH auth (two independent routers)
Status: **cases 2/3 PASS (negative controls) + case 1b PASS (verified delivery,
round 10 three-condition check)**; cases 4-7 **planned, not yet run** (after CI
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

## Pass criteria (from spec Appendix C, E-1)

Authorized connects; unauthorized fails. In addition: no secrets in logs,
fail-closed behavior in per-contact mode (ADR-019), and a repeatable run
artifact (chronological log excerpts of the two routers, minus secrets).
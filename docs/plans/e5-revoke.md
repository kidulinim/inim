# E-5 — runtime revoke: time to effect, cached LeaseSet, active sessions (design)

Spec v0.12 Appendix C, E-5: "Runtime revoke: time to effect, cached LeaseSet,
active sessions — Matches §7.9 claims or the claims are corrected". Register
AC-P1-E05. This plan checks every claim of §7.9 B against the pinned fork on
two routers, in one stand mode, `e5`, and adds fork patch `0021` for the gap
the research found.

- **Criteria:** [`e5-test-matrix.md`](e5-test-matrix.md), fixed before the
  first CI run. **Results:** [`e5-results.md`](e5-results.md).
- **Lanes:** L1 (patch `0021`), L2 (stand mode `e5`).
- **Owner decisions of 2026-12-15:**
  1. The gap of §3 is fixed in the router now, in the same delivery as E-5
     (patch `0021`), not only documented.
  2. The length of the daily window "on the real network" (ADR-018 C-5) is
     measured in Phase 4, with the real I2P transport, not in E-5: the stand
     is four routers on loopback. ADR-018 C-5 is corrected.
  3. The order of the revoke steps is measured as §7.9 writes it; a corrected
     order is proposed in the results.

## 1. What §7.9 B claims

| # | Claim (§7.9 B, ADR-018 C-6, §15.1) | Where tested |
|---|---|---|
| K1 | Step 2: after the republish without the client, `leaseset_verified` with the new `published` is the network confirmation; until then an old copy may still be served; "the window is measured in E-5" | rows 2, 8 |
| K2 | Step 3: "Removing a client key does not terminate existing sessions or cached LeaseSets" | rows 3, 7, 9 |
| K3 | Step 3: removing the contact's static key from the allowlist closes its sessions and tag sets; refusal is instant (ADR-018 C-6: "Instant refusal comes from F-4") | row 4 |
| K4 | Step 4: deleting my key-ring entry for the contact (my access to them) | row 6 |
| K5 | Step 6: "a client using the old credential cannot establish a useful connection" | rows 4, 5, 8, 11 |
| K6 | ADR-018 C-6: older copies "in peers' caches stay readable for that client until they expire (≤ lease lifetime, about 10 min, capped at midnight)" | row 7 |
| K7 | "Do not rotate the permanent Destination merely to revoke one client unless E-5 proves selective revocation impossible"; §15.1 "Other contacts after revoke: still authorized" | row 10 |
| K8 | §15.1 "Revoke with an established two-way session: sessions closed (by session count); next send fails; no further delivery" | rows 4, 5, 6 |

Step 1 (identify), step 5 (persist in `revocations`) and step 7 (the typed
result) are core work (Phase 4); E-5 shows the router signals step 7 is built
from (`allowlist.remove` result, `session_down`, `leaseset_verified`).

## 2. What the router does — read from the code (fork `0001–0020`)

| Fact | Code |
|---|---|
| F-4 checks the sender's static key only in the **New Session** handler. A New Session Reply, and Existing Session messages on a session the owner opened, are not checked. | `ECIESX25519AEADRatchetSession::HandleNewIncomingSession` (the only `IsAllowedStaticKey` call) |
| `allowlist.remove` revokes the session keyed by that static key and drops its tags (`session_down` reason `revoked`). A session the owner opened is in the map only after its NSR; one still waiting for it is not revoked. | `GarlicDestination::RemoveAllowedStaticKeys`, `RevokeECIESx25519Session`, `AddECIESx25519Session` |
| The owner can open a session to any destination whose LeaseSet it has: `GetRoutingSession` makes a New Session without asking the allowlist. | `GarlicDestination::GetRoutingSession` |
| A New Session for a static key that already has a session replaces it only if that session is older than 120 s (`ECIESX25519_RESTART_TIMEOUT`); otherwise "already exists" and the old one is kept. | `AddECIESx25519Session`, `CanBeRestarted` |
| After a republish every live session carries the new inner LeaseSet to its peer with the next message. | `SetLeaseSetUpdated` |
| `keyring.remove` evicts the contact's cached LeaseSet only if the owner had resolved the contact's b33 (the cache keys are recorded then). A copy that arrived inside the contact's own messages (E-4) under the contact's identity is not evicted otherwise. | `RemoveKeyRingKey`, `m_KeyRingCacheKeys` |
| `leaseset_verified` is one lookup to the closest floodfill: it proves that floodfill's copy, not every floodfill's. A floodfill floods a store it accepted from the owner to the others; each logs `NetDb: LeaseSet2 updated: <store hash>` when a newer copy replaces its old one. | `HandlePublishVerificationTimer` → `RequestLeaseSet`; `NetDb::HandleDatabaseStoreMsg`, `NetDb::AddLeaseSet2` |
| A republish reaches the network at most every 20 s (`PUBLISH_MIN_INTERVAL`); the check runs 5–8 s after the store acknowledgement; a LeaseSet change cancels a pending check. | `Destination.cpp` (E-6 results, F-5 test matrix) |
| A client's cached copy is used until `published + expires` of the inner LeaseSet; a b33 lookup is answered from it; the early refresh of a cached type-5 copy never succeeds (the request has no blinded key). | `LeaseSetDestination::FindLeaseSet`, `RequestDestinationWithEncryptedLeaseSet`, `CreatePublishVerificationCopy` |
| A client whose session was revoked at the owner still holds its side of it; its Existing Session messages fail at the owner with two log lines each (`Flags/static section AEAD verification failed`, `Can't handle ECIES-X25519-AEAD-Ratchet message`); after 90 s without receiving it opens a New Session, which F-4 drops. | `HandleNewIncomingSession`, `ECIESX25519_INACTIVITY_TIMEOUT` |

## 3. The gap: the owner re-opens a revoked contact's session

The research spike (2026-12-15, local stand, fork `0001–0020`, mode `ctl2`
with two extra steps, not committed) removed the client's key over the
control channel and then let the owner send one datagram to the client:

| Client's session age at the owner's send | Owner's message | Client's reply | `not_allowlisted` | Owner's sessions after |
|---|---|---|---|---|
| ≈ 10 s | delivered | lost (the client kept its old session: "already exists"); two error lines at the owner | 0 | 0 |
| > 120 s | delivered | **delivered, and 3 more client messages after it** | 0 | 1 |

So after a revoke a single owner send gives the revoked contact a two-way
channel past F-4. This is not a corner case in INIM: §6.6 item 4 keeps a
revoked contact in its MLS groups, and the binding retries every group
message to every member until it is delivered (ADR-021, frozen fanout). The
first group message after the revoke re-opens the session.

## 4. Patch `0021` — F-4 in both directions

When the allowlist is enabled, the owner neither opens nor uses a session
with a static key that is not on it, nor accepts a reply that would
establish one:

1. **Outbound.** `GarlicDestination::GetRoutingSession`, for a destination
   (not a router): an ECIES-X25519 destination whose static key is not
   allowlisted gets no session — neither a new one nor an existing one —
   and the caller gets none; a destination without an ECIES-X25519 key
   (ElGamal) gets none either. Router-bound messages (`WrapMessageForRouter`,
   floodfill lookups and publishes) are unchanged.
2. **Replies.** `HandleNewOutgoingSessionReply`: an NSR from a static key not
   on the allowlist (the key was removed while the owner's New Session was
   on the way) is dropped before it is decrypted, and counted as
   `not_allowlisted`.
3. **Enabling** the allowlist does not revoke live sessions (unchanged):
   the core turns it on when it creates the session (ADR-018 C-4), before
   any traffic. A session that existed before is no longer used for the
   owner's sends (1). Revoking on enable was considered and left out: E-3's
   mode turns the allowlist on before adding the peer's key while their
   sessions are live, and would lose them.
4. **What the core sees.** Over I2CP the refused send gets `MessageStatus` 5
   (`GuaranteedFailure`), as any send without a session. srv logs
   `Garlic: F-4 outbound session to a non-allowlisted key refused` at once
   for the first refusal after a quiet minute, then at most one summary line
   per 60 s with the count, as F-4's inbound drop line. No control-channel
   change: `status` and the `drops` event keep their four counters.
5. **Datagram sessions** of a `ClientDestination` (`DatagramSession`) handle
   a missing routing session (they dereferenced it); the queued messages are
   dropped, as when there is no path. Streaming already handles it
   (`Terminate`).

Unchanged: the allowlist off is stock behaviour; enrolment and migration
rules (ADR-005, still open) must, if they admit an unknown key, admit it in
both directions — a one-way exception would now be refused on the reply.
Not for i2pd-hardened: F-4 is INIM policy, as `0020`.

## 5. Stand mode `e5`

Four routers as always (`ff1`, `ff2`, `srv`, `cli`), I2CP and the control
channel over Unix sockets, no test hooks.

| | Router | LeaseSet lists | Key ring | In the test |
|---|---|---|---|---|
| **S** (`srv.keys`) | srv | K1, K2, K3 + self | C1, C2, C3 (S's credential for each) | the owner who revokes |
| **C1** | cli | S's credential + self | S → K1 | full revoke, §7.9 order |
| **C2** | cli | S's credential + self | S → K2 | control: stays authorised |
| **C3** | cli | S's credential + self | S → K3 | removed from the LeaseSet only |
| **R1**, **R3**, **R2** | cli | (private) | S → K1, K3, K2 | fresh sessions with the same credentials, empty caches |

S's allowlist (control channel): on, the static keys of C1, C2, C3. S is
subscribed to its F-5 events. Every message is a raw datagram with its own
I2CP nonce, so the final `MessageStatus` is matched to it; C1, C2, C3 each
send one numbered datagram per second to S from right after their own
baseline exchange to the end (a session nothing is sent on after the New
Session Reply expires at S).

**Sequence.** Baseline (two-way C↔S for all three) → **step 2**: S republishes
without K1 and K3, waits for `leaseset_verified` → 10 s → **step 3**:
`allowlist.remove` C1 → S's send to C1 after C1's session is older than
120 s (the gap) → **step 4**: `keyring.remove` C1, S's send again → fresh R1,
R3, R2 resolve → C1's cached copy is read again once it must have expired.
The mode takes about 20 minutes, most of it the wait for C1's copy to expire.

**Measured** (facts, not criteria): from the republish to the F-12 accept
line, the store acknowledgement, `leaseset_verified`, and each floodfill's
`LeaseSet2 updated`; the `allowlist.remove` round trip; C1's last delivered
datagram against the removal; the moment C1's cache stops answering against
its copy's expiry; the error lines C1's old session causes at srv.

## 6. Not covered

- The daily window on the real network (owner decision 2, Phase 4).
- A floodfill that missed the flood: on two floodfills both get the new copy;
  that a lagging floodfill serves the old copy until it expires is read from
  the code (`NetDb::ManageLeaseSets`), not run.
- Steps 1, 5, 7 (core), restart persistence of revocations (E-7).
- The idle-session observation of F-9 (a first message lost after 70 s idle):
  it is about the data plane, not revocation.
- Group membership of a revoked contact: with `0021` the binding's sends to
  that member fail; what the engine does with such a member is L3's (finding
  for the results, §15.1 / ADR-021).

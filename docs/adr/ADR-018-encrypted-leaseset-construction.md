# ADR-018: Encrypted LeaseSet construction — core over I2CP vs embedded ClientDestination

**Status: accepted (2026-12-07, owner).** Conditions (both held):

- the owner approves;
- the CI run of record is green for patches `0006`–`0007` and stand modes
  `els1`, `els2`, `elsdeny`, `elsrevoke`.

- **Spec:** v0.11, App. A F-2/F-3 (scope), §0.6, §3, §7.9 B.2, §7.10, App. D.
- **Unblocked by:** E-1 (passed).
- **Criteria:** [`adr018-test-matrix.md`](../plans/adr018-test-matrix.md).
- **Results:** [`adr018-results.md`](../plans/adr018-results.md).

## Question

INIM's Destination publishes an Encrypted LeaseSet2 (type 5) with per-client DH
authorisation. Who builds it — the core (Rust), handing it to the router over
I2CP, or the router's `ClientDestination`?

The answer decides:

- where the auth list (F-2) lives;
- where the padding (F-3) is done;
- who holds the Destination's signing key.

## Facts on the pinned base (i2pd 2.61.0 + INIM patches 0001–0005)

Code references are to the pinned tree.

1. **An I2CP session never builds its LeaseSet.** `I2CPDestination::PostCreateNewLeaseSet`
   sends RequestVariableLeaseSet with the leases whenever the tunnels change. The
   client answers with CreateLeaseSet2, which carries the LeaseSet and the
   encryption private keys (`I2CPSession::CreateLeaseSet2MessageHandler`). The
   router never receives the Destination's signing private key. CreateSession
   carries only the public Destination.

2. **A `ClientDestination` builds and signs the LeaseSet itself.** These are
   tunnels.conf, SAM and BOB destinations. The Encrypted LS2 is built from
   `m_AuthKeys` (`i2cp.leaseSetClient.dh.nnn`, read once in the constructor)
   with `LocalEncryptedLeaseSet2 (ls, keys, authType, authKeys)`. An I2CP
   session cannot use one: CreateSession always creates its own
   `I2CPDestination`.

3. **E-1 tested the server side only as a `ClientDestination`** (a server
   tunnel). The path INIM uses — an I2CP owner — was untested until this ADR.

4. **Defect: stock i2pd cannot ingest a client-built Encrypted LS2 with
   per-client DH.** `LocalEncryptedLeaseSet2 (identity, buf, len)`, the I2CP
   constructor, decrypts the inner layer with no client key, because the
   router has none. It fails (`LeaseSet2: Can't calculate authCookie: csk_i is
   not provided`, `Couldn't extract inner layer`) and leaves `m_StoreHash`
   indeterminate. The consequences:
   - the LeaseSet is published under a wrong key, so nobody can resolve it;
   - the router has no inner LeaseSet for its own use. It bundles its own
     LeaseSet into outgoing sessions (`ECIESX25519AEADRatchetSession.cpp`,
     `GetOwner ()->GetLeaseSet ()`), and `LeaseSetDestination::GetLeaseSet`
     returns the inner layer when it exists.

   Reproduced by unit check L1 in `tests/test-i2cp-els`.

5. **Defect: the F-4 options were read only by the `ClientDestination`
   constructor.** An I2CP session ignored `inim.allowlist*`. The gate itself
   (New Session handler) was already common to all destinations. Fixed by
   patch `0006`.

6. **A publish "confirmation" does not prove the floodfill holds the new
   version.**
   - The floodfill sends DeliveryStatus *before* it validates the store
     (`NetDb.cpp`: "we must send reply back before this check").
   - Upstream's publish verification for type 5 builds its comparison object
     from the router's **own** buffer, not from the floodfill's answer
     (`Destination.cpp`, "publishing verification doesn't have
     requestedBlindedKey"). Any type-5 answer under the store hash therefore
     counts as verified, even an older version.

7. **Nothing republishes at UTC midnight.** The own LeaseSet's expiry triggers
   nothing; a new LeaseSet is requested only on tunnel changes. The blinded key
   and the store hash change at 00:00 UTC.

8. **Every day there is a short window with nothing to find.** Found in CI run
   47712375941, mode `els1`, published at 23:59:16 UTC.
   - An Encrypted LeaseSet's expiry is capped at the next UTC midnight, the end
     of its blinding day.
   - A floodfill drops a LeaseSet once it has less than 51 s left
     (`LEASE_ENDDATE_THRESHOLD`, `NetDb::ManageLeaseSets`).

   So from about 23:59:09 UTC until the first LeaseSet of the new day is
   stored, a fresh lookup of a Secret Destination finds nothing. That
   LeaseSet cannot be published before 00:00:00: the blinded key belongs to
   the UTC day of `published`. Sessions already established are not affected,
   because a client caches the inner LS2 until its own expiry. The same holds
   for a `ClientDestination` (option B), so it does not change the decision.

## Options

| | **A. Core builds over I2CP** | **B. Embedded `ClientDestination`** | **C. Hybrid (router builds with delegated keys)** |
|---|---|---|---|
| Who signs | Core: inner with the Destination key, outer with the daily blinded key | Router (holds the Destination signing key) | Router with a daily blinded key and an offline-signed transient key handed over by the core |
| Fit with §3 / §4 | Exact: core ↔ router over I2CP; only the core changes keys and auth lists | Needs a non-I2CP data plane (an I2CP session cannot attach to a `ClientDestination`): a private API, against §4 (SAM not used) and §7.10 | I2CP data plane kept; two new key-delegation channels |
| Key custody | Signing key never in the router (C++ that parses network input) | Signing key in the router heap and key file | Daily keys in the router |
| Fork work | F-12 (ingest + validate, about 170 lines of code), F-4 options for I2CP | F-2 (runtime list, republish, confirmation), F-3 padding, LS-key injection, key injection, data-plane API | F-2, F-3, both delegations, daily handoff |
| Auth-list changes | Core rebuilds and republishes (unsolicited CreateLeaseSet2); no fork state | Router state, kept in sync over F-8; re-pushed after every router restart (E-7) | As B |
| Midnight | Core timer: new day's LeaseSet at 00:00 UTC | Waits for the next tunnel change (minutes without a resolvable LeaseSet) | As B unless added |
| Router restart (E-7) | Router holds nothing persistent for the Destination | Key files and auth list in the router | Delegated keys re-handed |
| Pure-Rust router later (§7.10) | Standard I2CP + documented INIM extensions | Must re-implement the private API | As B |
| Core cost | ELS2 crypto in Rust: blinding (RedDSA), 2 layers, DH client auth, LS2 serialisation | None for LeaseSets | Delegation logic |
| Proven on the stand | Yes, with this ADR (`els*` modes) | Only as the E-1 server tunnel, not as INIM's data path | No |

## Decision

**Option A. The core builds, encrypts and signs the Encrypted LeaseSet2 and
hands it to the router in CreateLeaseSet2. The router validates it (F-12) and
publishes it.**

## Rationale

- It is the architecture the spec already describes (§3, §4, v0.11 §0.8: the
  core hands its stable LeaseSet keys to the router in CreateLeaseSet2). B and
  C need a second data or control path that the spec rejects.
- The Destination's signing key stays in the core. On desktop and headless,
  the router is a separate process; a compromised router cannot sign new
  LeaseSets for the Destination.
- F-2 and F-3 become core logic in Rust with no router state. The router part
  that remains is small and testable: ingestion and validation, plus the
  confirmation event in F-5.
- The router checks every core-built LeaseSet before publishing it. It
  decrypts the LeaseSet with the self entry and verifies the inner signature,
  identity, key and expiry. A core bug is refused at the router instead of
  being published unreadable. This gives Phase 4 a conformance check of the
  Rust builder for free.
- Midnight and revocation timing are under the core's control.

## How the router reads a LeaseSet it did not build (self entry)

The router holds none of the clients' DH keys, so the core adds **one more
client-auth entry for the public half of its own ECIES-X25519 LeaseSet key**.
The router already receives the private half in CreateLeaseSet2, because it
decrypts New Sessions with it.

With that key, the router reads the inner layer through i2pd's own client path
(`LeaseSet2 (buf, len, blindedKey, nullptr, secret)`). It needs:

- no new secret;
- no new I2CP message or option to carry a key;
- no change to the published format. The entry is 40 random-looking bytes like
  any other, it hides in the padding buckets (F-3), and its position is
  shuffled.

Rejected alternatives:

- **A separate router key passed in a session option.** It is a new secret on
  I2CP.
- **The core sends the inner LS2 alongside.** It needs a non-standard
  CreateLeaseSet2 framing, and the router could not check that the inner LS2
  it holds matches the published LeaseSet.

## Consequences

### Fork

- **F-12 (new requirement), patch `0007`.** `LocalEncryptedLeaseSet2` gets an
  I2CP constructor that accepts a client-built Encrypted LS2 only if all of the
  following hold:
  - the outer signature verifies;
  - the blinded key is this identity's for the published UTC day;
  - the expiry stays within that day;
  - the inner layer decrypts with the session's X25519 key (self entry);
  - the inner LS2 is a standard LS2 of this identity and lists that key;
  - per-client auth is present when `inim.requireClientAuthLeaseSet=true`.

  Then the store hash is the published day's. Otherwise the store hash stays
  zero, nothing is published, and the reason is logged without key material.

  `I2CPDestination::LeaseSet2Created` applies two more rules:
  - **a published time not newer than the current one is refused**, because
    floodfills keep only newer versions and acknowledge before they check;
  - **under the option, any other LeaseSet type is refused.**

  A refusal of a pending creation lets the 10 s creation timeout end the
  session, so the client sees it. A refused republish keeps the previous
  LeaseSet. Also fixed: the inner-layer key input was read uninitialised when
  no client cookie matched.
- **F-4, patch `0006`.** The allowlist options are read by `LeaseSetDestination`,
  so I2CP sessions get them.
- **F-2, fork part.** Accept unsolicited CreateLeaseSet2 as a republish (F-12,
  check I5), and report confirmation through F-5 (below). No runtime auth list
  in the router.
- **F-3.** Nothing in the fork. The router accepts any client count up to the
  format limit; the capacity is measured in E-6.
- **F-5 must define two LeaseSet events.**
  - `leaseset_published {store_hash, published}`: DeliveryStatus received. This
    is **not** proof.
  - `leaseset_verified {store_hash, published}`: the floodfill's copy is
    byte-equal to the current version.

  The F-5 patch fixes upstream's verification (fact 6: compare the received
  buffer) and covers it with a test.

  **Implemented in patch `0009` (2026-12-08):** both events, plus
  `leaseset_verify_failed {.., reason, found_published}`. The fix and its unit
  test E3 are in [`f5-events.md`](../plans/f5-events.md) §3. The `ev1` stand
  run shows that the router publishes only its current LeaseSet: a version
  replaced before its publish is never stored. A core therefore waits for
  `leaseset_verified` with `published` ≥ the version that matters, as C-6
  says.

### Core (Phase 4, `inim-i2cp` / `I2pTransport`)

| # | Requirement |
|---|---|
| C-1 | **Inner LS2.** Standard LS2 signed with the Destination key, flag `published-encrypted`. Leases come from the last RequestVariableLeaseSet. Key sections: the profile's stable ECIES-X25519 key(s) (§6.5, §9.3), the same keys handed over in CreateLeaseSet2. |
| C-2 | **Outer Encrypted LS2.** RedDSA blinding (sig type 11) for the UTC day of `published`, both layers, DH client auth. The entries are, in random order: one per authorised contact, the **self entry**, and dummy entries up to the size bucket (F-3, E-6; one bucket, T = 82, owner 2026-12-17). No PSK, no auth type 0. |
| C-3 | **Timestamps.** `published` strictly increasing per Destination, including two answers to RequestVariableLeaseSet within one second. The router can ask again within the same second; the core then waits for the next second. An equal `published` is refused, and a refused pending creation ends the session (CI run 47712375941, `elsdeny`). `published + expires` ≤ min(last lease end, next 00:00 UTC). |
| C-4 | **Session options.** `inim.requireClientAuthLeaseSet=true`; the F-4 options (or F-8 commands). Never `i2cp.leaseSetPrivKey`: it is refused (F-1, patch `0002`). |
| C-5 | **Republish.** Answer every RequestVariableLeaseSet within 10 s (`I2CP_LEASESET_CREATION_TIMEOUT`), otherwise the router ends the session. Republish without being asked on every auth-list change, and at 00:00:00 UTC with the new day's LeaseSet (`published` ≥ midnight). The router may delay a publish by up to 20 s (`PUBLISH_MIN_INTERVAL`). The daily window of fact 8 is unavoidable: a lookup that fails between 23:59:00 and 00:01:00 UTC is retried after 00:00:30, not reported as "unreachable". The length of the window on the real network is measured in Phase 4, with the real I2P transport (owner decision 2026-12-15: E-5's stand is four routers on loopback and cannot show it; earlier text: "measured in E-5"). |
| C-6 | **Revocation (§7.9 B.2).** `router_confirmed` only on an F-5 `leaseset_verified` with `published` ≥ the version that dropped the client. Older copies at floodfills and in peers' caches stay readable for that client until they expire (≤ lease lifetime, about 10 min, capped at midnight). Instant refusal comes from F-4 (§7.9 B.3). Measured in E-5 (CI run 49534927143): `allowlist.remove` answered in 1 ms, nothing the contact sent after it delivered; `leaseset_verified` 6–7 s after a republish in steady state, both floodfills updated in the same second; a revoked contact's copy readable until it expires, and refreshed by the republish while its session is live — so §7.9 B runs steps 3 and 4 before step 2. |
| C-7 | **Interop.** The core's LeaseSet must pass F-12. In Phase 4 the `els*` stand modes run with the Rust builder instead of `e1-keyhelper build-els`. Implemented in Phase 4 WP2 (2026-12-18): `crates/inim-els`, byte-equal to i2pd's own builder for the same randomness; the stand modes take it through `E1_ELS_BUILDER` in `e1-run.sh` (criteria W1 … W8 in [p4-test-matrix.md](../plans/p4-test-matrix.md)); verified by CI run 50167011729 (commit `7f64702`): `els1`, `els2`, `elsdeny`, `elsrevoke` pass with every LeaseSet built by `inim-els`. The dummy entries of C-2 are DH entries for random X25519 keys with the top bit clear, as every real key; the inner LeaseSet lists at most 3 leases (ADR-023). |

### Specification (proposed for v0.12)

- **App. A:**
  - add **F-12**: I2CP ingestion of a client-built Encrypted LS2 with
    per-client DH, as above;
  - F-2: the fork part = republish acceptance (F-12) + confirmation event (F-5);
  - F-3: core only.
- **App. A F-5:** the two LeaseSet events and the meaning of "verified".
- **§7.9 B.2:** "wait for a network confirmation" = F-5 `leaseset_verified`
  with the new `published`; state the old-copy window.
- **§7.10:** `revoke_client` returns `router_confirmed` only on that event.
- **App. B:**
  - `i2cp.leaseSetClient.dh.nnn` — not used over I2CP: the core builds the
    list;
  - add `inim.requireClientAuthLeaseSet`;
  - add `inim.allowlist*` for I2CP sessions.
- **App. D:** ADR-018 decided: Option A.

### Register

- F-12 is added (AC-P1-F12).
- F-2 and F-3 are no longer blocked:
  - F-2 becomes the fork part above;
  - F-3 becomes a core requirement, measured in E-6.
- G02 is completed by the run of record of this ADR.
- F-4 keeps COMPLETE, with the I2CP-session evidence (`elsdeny`) added and
  fact 5 recorded in the audit log.

## Verification

- **Unit:**
  - `tests/test-i2cp-els`: L1–L10 ingestion, I1–I5 `I2CPDestination`;
  - `tests/test-allowlist` check 5;
  - mutations M1–M7 (`adr018-test-matrix.md`).
- **Stand.** Each mode tests one part:

  | Mode | Shows |
  |---|---|
  | `els1` | A core-built LeaseSet is published under the right store hash, resolved by an authorised client, and carries traffic both ways. |
  | `els2` | A client outside the list cannot read it. |
  | `elsdeny` | F-4 works on an I2CP session. |
  | `elsrevoke` | An unsolicited republish without the client locks a fresh lookup out. |
- **CI:** run of record for the enforce part is the Appendix B run [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486) (patch `0020`, mode `apb`; `adr018-results.md` for the earlier F-4/ADR-018 runs).

## Not decided here

- PSK client auth: not used (App. B B05).
- Offline (transient) signing keys for the inner LS2: not used now; F-12
  accepts them.
- More than one LeaseSet per profile ("lanes", §7.5): decided in
  [ADR-023](ADR-023-lanes.md) (owner, 2026-12-17).

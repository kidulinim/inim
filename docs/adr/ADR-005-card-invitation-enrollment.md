# ADR-005: Card / Invitation / Enrollment formats, state machine, migration

**Status:** decisions **accepted** (owner, 2026-12-17): enrollment through a
separate enrollment Destination (App. E item 4), and a new **public contact
link** — multi-use, revocable, off by default. Field lists below are the
design; the exact CBOR keys are frozen in this ADR at the start of Phase 4
WP4, before any enrollment code ([p4-plan.md](../plans/p4-plan.md)). Profile
event: decided in Phase 3 (2026-12-14), unchanged.

All INIM-own structures use the ADR-003 CBOR profile. Every signature is
BIP-340 by the signer's npub over `"INIM/<object>/v1" || canonical_cbor(fields)`.
This is an INIM extension, not part of Marmot, and is documented as such.

## Destinations used for contact establishment

| Destination | Lives | F-4 allowlist | Client list of its Encrypted LeaseSet | Accepts |
|---|---|---|---|---|
| **Lane** (ADR-023) | persistent | on: static keys of the peers placed in it | the peers' client keys | everything a peer sends (frames, §6.3) |
| **Enrollment Destination** | while one or more one-time invitations are outstanding, + 10 min grace | off | one `ik` per outstanding invitation | `ENROLL_REQ` only |
| **Link Destination** | from creation of a public link until the owner revokes it | off | the link's `lk` | `ENROLL_REQ` only, rate-limited |

- All three publish Encrypted LeaseSets with DH client auth, built by the
  core (ADR-018) and padded to the one bucket, T = 82 (App. E item 3, 2026-12-17):
  every INIM LeaseSet looks the same.
- Enrollment and link Destinations get fresh keys when created; nothing
  links them on the network to the profile's lanes. Their tunnel pools are
  small (quantity 1–2) because they carry only enrollment traffic.
- The main reason for them: a lane's allowlist stays strict at all times.
  A narrow exception in the router (option a of v0.12 §6.5) would have
  re-admitted unknown keys on the main address while an invitation is open —
  revoked contacts included, since a revoked key is "unknown" again — and
  needed a router change. Rejected.
- Both directions of F-4 (patch `0021`): the invitee's lane must allowlist
  the enrollment/link Destination's static key to send `ENROLL_REQ`
  (outbound) and to receive `ENROLL_RESP` (inbound). That is why the
  Invitation carries that key, and why `ENROLL_RESP` comes from the same
  Destination that received the request.

## Objects

**ContactCard** (`INIM/card/v1`; no secrets; names **one lane**, ADR-023):
`v`, `npub`, lane `dest_b33` (+ flags: secret-required, auth = DH),
`ecies_static_pub[]` (the X25519 key(s) of the lane's LeaseSet encryption
section, one per enc type in use; owned, persisted and kept stable by the
core, §9.3), `features[]`, `created_at`, `sig`. A card is never published;
it is handed to the peer placed in that lane (`ENROLL_RESP`,
`transport.offer`, `card.update`).

**Invitation** (`INIM/invite/v1`), one object with two modes:

| Field | `once` (one-time invitation) | `link` (public contact link) |
|---|---|---|
| `v`, `mode` | `1`, `"once"` | `1`, `"link"` |
| `npub` | inviter | link owner |
| `id[16]` | `invite_id` | `link_id` |
| `enroll` | enrollment Destination: `b33`, `ecies_static_pub[]` | link Destination: `b33`, `ecies_static_pub[]` |
| `key` | `ik_priv`: X25519 client-auth key for the enrollment Destination | `lk_priv`: the same for the link Destination; public by design |
| `expires_at` | 10 min in person, 24 h remote (defaults) | none by default; the owner may set one |
| `policy_hint` | `auto_accept` / `ask` | always `ask` for humans |
| `name?` | optional hint ≤ 64 chars, shown unverified (§5.4) | same |
| `sig` | by `npub` over all fields | same |

Encodings: QR, and the text URI `inim://i/<base64url(cbor)>` (agents cannot
scan QR). The UI tells the two modes apart before anything is sent.

What an Invitation does **not** carry any more: the inviter's lane card. The
invitee learns the inviter's lane only in `ENROLL_RESP`, after acceptance; a
photographed or leaked invitation or link discloses no lane address.

**`ENROLL_REQ` body** (frame type 8; signed by the invitee, `INIM/enroll-req/v1`):
`id` (invite or link id), inviter `npub`, the enrollment/link Destination's
hash (binds the request to that Destination), the invitee's **card** (the
invitee's lane in which the inviter is placed), `kBA_pub` (client key for the
inviter's lane; private half stays with the invitee), `kAB_priv` ⟶
(bootstrap client key for the invitee's lane), the invitee's KeyPackage
event (Marmot JSON, opaque), `nonce[16]`, `created_at`, `sig`. Sent as a
Datagram2 (the first unit to a peer, §7.4).

**`ENROLL_RESP` body** (frame type 9; signed by the inviter, `INIM/enroll-resp/v1`):
`id`, `req` = SHA-256 of the request body it answers, `result`
(`accepted` / `consumed` / `expired`), on `accepted` the inviter's **card**
(the lane in which the invitee is placed), `sig`. A rejected link request
gets no answer (below).

**MLS app payloads** (kind 30078, `d` tags registered in ADR-003):
`inim.transport.rotate.v1` (`k_pub` for the receiver's lane, `seq`),
`inim.transport.offer.v1` (target npub, `k_pub` for the target's lane, the
sender's card for the lane in which it places the target), `inim.card.update.v1`
(a new card of the sender's lane: key change, migration).

## Protocol — one-time invitation (Alice invites Bob)

1. **Alice creates it.** She generates `ik`, starts the enrollment
   Destination if none is running, adds `ik_pub` to its client list (label
   `invite:<id>`, expiry), republishes, and signs the Invitation. At most 8
   outstanding one-time invitations by default; they no longer use slots of
   any lane.
2. **Bob imports it.** He verifies the signature and expiry. He places Alice
   in one of his lanes (ADR-023) and builds the card of that lane; generates
   `kBA` and `kAB`; authorizes `kAB_pub` on that lane (label `bootstrap:<id>`,
   expiry = invitation expiry + 1 h); adds the enrollment Destination's
   static key to that lane's allowlist; puts `ik_priv` in the key ring for
   the enrollment Destination's b33; creates a KeyPackage.
3. **Bob → Alice `ENROLL_REQ`** to the enrollment Destination, from his lane.
4. **Alice validates:** invitation valid, unexpired, unused; signatures; the
   sending Destination (Datagram2, router-proven, F-9) equals the hash in
   Bob's card; KeyPackage valid (engine validation incl. the account
   identity proof), credential identity = Bob's npub. Policy `auto_accept`
   or `ask` (human default: shows Bob's npub, waits for confirmation).
5. **Alice accepts:** places Bob in one of her lanes (creating it if needed,
   and waiting for its `leaseset_verified`); adds Bob's static keys to that
   lane's allowlist; authorizes `kBA_pub` there (label `contact:<npub>`,
   republish); stores `kAB_priv` in the key rings of that lane and of the
   enrollment Destination for Bob's b33; marks the invitation consumed
   (first confirmed npub wins; later requests get `consumed`).
6. **Alice → Bob `ENROLL_RESP`** from the enrollment Destination. Bob checks
   it, stores Alice's card, adds her lane's static key to his lane's
   allowlist, and acknowledges (`DELIVERED`).
7. **Welcome.** On that acknowledgement Alice creates the 1:1 group with
   Bob's KeyPackage and sends the Welcome as an `EVENT` from her lane to his.
   The conversation is *established* only after Bob's MLS processing and
   persistence (§8.4); then both send `profile.update` (§5.4).
8. **Cleanup:** Alice removes `ik` from the enrollment Destination's list and
   republishes; the Destination closes 10 min after its last invitation is
   consumed or expired. Bob removes the enrollment Destination's key from his
   allowlist and key ring.
9. **SAS (optional, recommended for remote invitations):** a 6-digit code
   from `H(id, alice_npub, bob_npub, alice_lane_dest, bob_lane_dest, kBA_pub)`.
10. **Credential rotation** within 1 h of establishment: each side replaces
    the credential it did not generate (`transport.rotate`; Alice issues
    `kAB'` for Bob's lane, Bob authorizes it, confirms in MLS, Alice switches,
    Bob removes `kAB`). Unrotated bootstrap credentials are auto-revoked at
    expiry. Afterwards no private authorization key has ever crossed the
    network except bootstrap ones, and those are revoked.

## Protocol — public contact link (new, owner 2026-12-17)

For a user who chooses to accept contact requests from people they do not
know. **Off by default.** The UI says, before the first link is created:
anyone who sees the link can ask to become your contact; you decide each
request; the link shows your npub and optional name, not your address;
revoking it stops new requests at once.

- **Creating a link** starts a link Destination with fresh keys and `lk`;
  the Invitation (`mode = link`) carries `lk_priv` openly. A profile may
  hold several links (default cap 4), each revocable on its own. The
  discovery link that makes a person findable by npub alone is one more
  link of this kind, published under npub-derived slots
  ([ADR-024](ADR-024-discovery-by-npub.md), owner 2026-12-17).
- **Requests.** A requester does steps 2–3 as above (bootstrap expiry =
  the request lifetime, 14 days). At the link Destination Alice's core does
  only cheap checks on arrival — size (≤ 4 fragments), CBOR, signature, link
  id, binding to this Destination, rate — and puts the request in the
  **request queue** without validating the KeyPackage yet.
- **Limits** (defaults, per link): 20 new requests per hour enter the queue;
  the queue holds at most 100 pending requests (beyond that the oldest
  expires); one pending request per requester npub (a newer one replaces
  it); a pending request lives 14 days. Everything beyond is dropped and
  counted (diagnostics without secrets).
- **Decision.** Each request is an `approval_required` item (human UI,
  supervising agent, §10.3). **Accept** runs steps 4–8 (full validation
  first) with the link Destination in place of the enrollment Destination;
  the request is then removed. **Reject** deletes the request — card,
  KeyPackage and all — and sends nothing: a rejected stranger learns no
  more than one who is still waiting. **Block** — of a request, or later of
  an accepted contact — puts the npub on the profile's **blocklist** (only
  the npub is kept): its requests through any of the profile's links are
  dropped on arrival and never enter the queue, and if it is a contact its
  transport access is revoked as in §7.9 B, so nothing it sends is
  delivered any more. The link keeps working for everyone else. Unblock
  removes the entry.
- **Requests are not messages:** they are collected in their own list and do
  not raise a notification each; the UI shows how many are waiting.
- **Revoking a link** destroys its Destination and deletes its keys; the old
  link reaches nothing any more. Requests already in the queue stay for a
  decision unless the user clears them. A new link is a new Destination.
- **What a stranger learns:** before acceptance — the owner's npub, the
  optional name and the link Destination's address; after acceptance — the
  card of the lane they are placed in. **What the owner learns from a
  request:** the requester's npub, card (an address) and KeyPackage; deleted
  on reject.
- **Accepted risks** (spec §14.2): spam requests, and a requester's
  KeyPackage held for up to 14 days. A spammer can make new npubs at no
  cost, so a block stops one identity, not the person: the hourly limit and
  the queue cap bound how many requests new identities can put in front of
  the owner, and a link under a wave of new identities is revoked and
  replaced. Proof-of-work per request may be added later if this is not
  enough.

## State machines

All steps are idempotent, keyed by `(id, requester npub)`: retries,
duplicates, restarts and expired KeyPackages (a fresh one is asked for).

- **Invitee:** `imported` → `requested` (ENROLL_REQ unacknowledged / acknowledged)
  → `accepted` (ENROLL_RESP stored) → `established` (Welcome processed) →
  `rotated`; or → `expired` / `consumed` / `rejected (timeout)`.
- **Inviter, one-time:** `outstanding` → `claimed` (valid request, `ask`
  pending) → `consumed` → `established` → `rotated`; or → `expired`.
- **Link owner, per request:** `queued` → `accepted` → `established` →
  `rotated`; or → `rejected` / `blocked` / `expired`.
- Every transition is persisted before its effect leaves the core; after a
  restart each side resumes from its last persisted state.

## Destination migration (lost device)

An unknown Destination may only deliver MLS-protected `EVENT` frames; a
`card.update` from a known leaf updates `peer_auth` and the allowlist of the
lane the peer is placed in; everything else is dropped.

## Profile event (spec §5.4; decided in Phase 3, 2026-12-14)

- A NIP-01 **kind-0** event signed by the npub (BIP-340, the k256 code that
  signs account proofs); content JSON with `name` (≤ 64 characters),
  `display_name` (≤ 64), `about` (≤ 256) and INIM's `automated` (bool);
  every other field is dropped from what INIM shows; event ≤ 2 048 bytes.
- Inside MLS: a Marmot app event of kind 30078 with `["d", "inim.profile.v1"]`
  (ADR-003); accepted only if the signature verifies, the pubkey is the
  MLS-authenticated sender, it is within limits and newer than the stored
  one; otherwise ignored and counted.
- Sent after a 1:1 is established (the Welcome's DELIVERED, or the join) and
  on every change, into groups by default.
- Shown: petname if set; else the self-declared name marked unverified with
  the npub fingerprint (first 8 hex digits, 4+4).
- Import: a pasted kind-0 of the own npub is verified and kept with its
  signature; editing re-signs. Verified by F1–F4 (p3-results.md).

## Verification

§15.1 rows AC-T-01 … AC-T-05 (tampered/expired cards and invitations, reuse
after consumption, replay and concurrent claims, interrupted enrollment at
each step with restart, bootstrap expiry and rotation), AC-T-10 (unknown
Destinations, migration), and the new **AC-T-30** (public link: queue,
limits, accept, reject leaves nothing, a blocked npub's requests dropped on
every link and its contact access revoked while the link keeps working for
others, revoke stops new requests, no lane address before acceptance).
Criteria in the Phase 4 matrix before the first run.

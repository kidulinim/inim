# ADR-005: Card / Invitation / Enrollment formats, state machine, migration

**Status:** decisions **accepted** (owner, 2026-12-17): enrollment through a
separate enrollment Destination (App. E item 4), and a new **public contact
link** — multi-use, revocable, off by default. **Wire formats frozen**
2026-12-18 (Phase 4 WP4 patch A, before any enrollment code;
[p4-plan.md](../plans/p4-plan.md)): section [Wire formats
(frozen)](#wire-formats-frozen), vectors and an independent checker;
verified by CI run of record 50192144451 (commit `7abaac1`). Owner
decision of 2026-12-18: a request carries an optional unverified name and
note; one text rule for names and notes. The interface to the transport is
[ADR-025](ADR-025-core-transport-interface.md). Profile event: decided in
Phase 3 (2026-12-14), unchanged. **One-time invitations implemented**
2026-12-18 (Phase 4 WP4 patch B1, on the simulated network; verified by CI
run of record 50348896434, commit `5411041`): section
[Implementation notes (patch B1)](#implementation-notes-patch-b1). **Public
link, blocklist and revocation implemented** 2026-12-19 (Phase 4 WP4 patch
B2, on the simulated network; verified by CI run of record 50486313452,
commit `5f7fe45`): section
[Implementation notes (patch B2)](#implementation-notes-patch-b2).
**Rotation implemented** 2026-12-19 (patch C1, on the simulated network;
verified by CI run of record 50519613258, commit `71e8264`): section
[Implementation notes (patch C1)](#implementation-notes-patch-c1).
**Destination migration and transport offers implemented** 2026-12-20
(patch C2, on the simulated network; verified by CI run of record
50639384884, commit `3975a69`), with the end of an unanswered offer
(patch C2b, note 8; verified by CI run of record 50656747578, commit
`2774432`): section
[Implementation notes (patch C2)](#implementation-notes-patch-c2). Later
notes: patches D1, D3, D4 and **D10** (a person found by npub, 2026-12-23).

All INIM-own structures use the ADR-003 CBOR profile. Every signature is
BIP-340 by the signer's npub over the 32-byte message
`SHA-256("INIM/<object>/v1" ‖ canonical_cbor(fields without sig))`: a 32-byte
message is what every BIP-340 implementation signs alike (frozen
2026-12-18). This is an INIM extension, not part of Marmot, and is
documented as such.

## Destinations used for contact establishment

| Destination | Lives | F-4 allowlist | Client list of its Encrypted LeaseSet | Accepts |
|---|---|---|---|---|
| **Lane** (ADR-023) | persistent | on: static keys of the peers placed in it | the peers' client keys | everything a peer sends (frames, §6.3) |
| **Enrollment Destination** | while one or more one-time invitations are outstanding, + 10 min grace | off | one `ik` per outstanding invitation | `ENROLL_REQ` only (and the `ACK`s of its own `ENROLL_RESP`, 2026-12-18) |
| **Link Destination** | from creation of a public link until the owner revokes it | off | the link's `lk` | `ENROLL_REQ` only, rate-limited (and the `ACK`s of its own `ENROLL_RESP`) |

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
`v`, `npub`, the lane's Destination in **compact form** (below),
`ecies_static_pub[]` (the X25519 key(s) of the lane's LeaseSet encryption
section, one per enc type in use; owned, persisted and kept stable by the
core, §9.3), `features[]`, `created_at`, `sig`. A card is never published;
it is handed to the peer placed in that lane (`ENROLL_RESP`,
`transport.offer`, `card.update`).

*Why not a b33 address (corrected 2026-12-18):* a b33 carries only the
Destination's signing key, but the Destination hash — which the router
proves for a Datagram2 sender (F-9) and which step 4 compares with the card
— is SHA-256 of all 391 bytes, which also hold the identity's X25519 key
and a random padding block. The compact form (signing key, identity X25519
key, padding block: 96 bytes) gives the whole Destination of the INIM shape,
and from it the hash, the b33 (client-auth flag set: every INIM LeaseSet is
encrypted with DH client auth, §7.1, so the flags of the earlier design are
implied by `v = 1`) and the key-ring id. Any other Destination is caught by
the hash check after resolution (ADR-025 E6).

**Invitation** (`INIM/invite/v1`), one object with two modes:

| Field | `once` (one-time invitation) | `link` (public contact link) |
|---|---|---|
| `v`, `mode` | `1`, `0` (`once`) | `1`, `1` (`link`) |
| `npub` | inviter | link owner |
| `id[16]` | `invite_id` | `link_id` |
| `enroll` | enrollment Destination: compact form, `ecies_static_pub[]` | link Destination: compact form, `ecies_static_pub[]` |
| `key` | `ik_priv`: X25519 client-auth key for the enrollment Destination | `lk_priv`: the same for the link Destination; public by design |
| `expires_at` | 10 min in person, 24 h remote (defaults); at most 7 days | none by default; the owner may set one |
| `policy_hint` | `auto_accept` / `ask` | always `ask` for humans |
| `name?` | optional hint ≤ 64 chars, shown unverified (§5.4), text rule below | same |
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
(bootstrap client key for the invitee's lane), the invitee's KeyPackage as
**TLS-serialized bytes**, as `KP_RESP` carries it (ADR-021 item 4; corrected
2026-12-18 — the earlier "Marmot JSON" predates ADR-021), `nonce[16]`,
`created_at`, optional **`name`** (≤ 64 characters) and **`note`** (≤ 256
characters; owner decision 2026-12-18, both under the text rule below),
`sig` over all of it. The signer is the npub of the invitee's card. Sent as
a Datagram2 (the first unit to a peer, §7.4).

*Name and note* (owner, 2026-12-18): one format for one-time invitations and
links; a stranger's request with only an npub cannot be decided, the note
works as the "message request" of other messengers. No kind-0 profile in a
request: §5.4 keeps the profile for people already in an MLS conversation,
and the full profile still arrives by `profile.update` after acceptance.
Shown marked unverified with the npub fingerprint (a petname set by the
user wins), isolated in direction, links never active, untrusted text for
agents (§10.5); deleted on reject, block and expiry. The limits (20 per
hour, queue 100) are unchanged; the request stays within 4 fragments.

**`ENROLL_RESP` body** (frame type 9; signed by the inviter, `INIM/enroll-resp/v1`):
`id`, the inviter's `npub` (the signer; frozen 2026-12-18 so that a
`consumed` or `expired` answer, which has no card, names its signer too),
`req` = SHA-256 of the exact request body bytes it answers, `result`
(`accepted` / `consumed` / `expired`), on `accepted` the inviter's **card**
(the lane in which the invitee is placed; its npub is the inviter's) and, if
the inviter has an open request of its own to the invitee, the client key of
that request (added 2026-12-22, patch D4 note 1), `sig`. A rejected link
request gets no answer (below).

**MLS app payloads** (kind 30078, `d` tags registered in ADR-003; the
event's content is base64url without padding of the payload's CBOR map):
`inim.transport.rotate.v1` (`k_pub` for the receiver's lane, `seq`; and the
receiver's "applied" for that `seq`), `inim.transport.offer.v1` (target npub,
`k_pub` for the target's lane, the sender's card for the lane in which it
places the target), `inim.card.update.v1` (a new card of the sender's lane:
key change, migration). They are authenticated by MLS; the cards inside
carry their own signature, and the node checks that a card's npub is the
MLS sender's.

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
3. **Bob → Alice `ENROLL_REQ`** to the enrollment Destination, from his
   lane, once its LeaseSet lists `kAB_pub` (E3 for that client-list
   version; owner decision 2026-12-20, patch D1 note 1).
4. **Alice validates:** invitation valid, unexpired, unused; signatures; the
   sending Destination (Datagram2, router-proven, F-9) equals the hash in
   Bob's card; KeyPackage valid (engine validation incl. the account
   identity proof), credential identity = Bob's npub. Policy `auto_accept`
   or `ask` (human default: shows Bob's npub, waits for confirmation; not
   if Alice has an open request to Bob herself, patch D4 note 2).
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
    `kAB'` for Bob's lane; Bob replaces `kAB` by `kAB'` on his list in one
    client-list version and confirms in MLS after E3 for it; Alice then
    switches — amended by ADR-025 "Capacity of a lane", patch C1: no overlap
    of the two keys, so a full lane rotates its last contact too).
    Unrotated bootstrap credentials are auto-revoked at expiry. Afterwards
    no private authorization key has ever crossed the network except
    bootstrap ones, and those are revoked.

## Protocol — public contact link (new, owner 2026-12-17)

For a user who chooses to accept contact requests from people they do not
know. **Off by default.** The UI says, before the first link is created:
anyone who sees the link can ask to become your contact; you decide each
request; the link shows your npub and optional name, not your address;
revoking it stops new requests at once.

- **Creating a link** starts a link Destination with fresh keys and `lk`;
  the Invitation (`mode = link`) carries `lk_priv` openly. A profile may
  hold several links (default cap 4), each revocable on its own. (Being
  found by npub alone needs no link: whoever looks for a person leaves a
  one-time invitation in that person's request box,
  [ADR-024](ADR-024-discovery-by-npub.md), owner 2026-12-22.)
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
- **Revoking a link** stops it at once: its Destination stops publishing
  (the old link resolves to nothing any more) and every request naming its
  `link_id` is dropped on arrival. Requests already in the queue stay for a
  decision unless the user clears them. Because an `ENROLL_RESP` must leave
  from the Destination that received the request (F-4 works both ways, the
  requester's lane admits only that Destination's key), the link's keys are
  kept until the last queued request of that link is decided or expires
  (at most 14 days); its session is opened again only to answer an accepted
  request, then the keys are deleted (corrected 2026-12-18: the earlier text
  deleted the keys at once and kept the queue, which could not both hold).
  A new link is a new Destination.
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

## Wire formats (frozen)

Frozen 2026-12-18 (Phase 4 WP4 patch A). One addition since, before any
release: the optional `o` of `ENROLL_RESP` (patch D4, 2026-12-22); every
object without it keeps its bytes and its vectors. Code: `crates/inim-wire`
(`contact`, `text`). Vectors: `crates/inim-wire/vectors/contact.v1.json`;
independent checker: `crates/ci/contact-vectors.py` (standard-library
Python, its own CBOR, BIP-340 and Destination code; it also passes the
published BIP-340 vectors). Rows N1 … N7 of
[p4-test-matrix.md](../plans/p4-test-matrix.md).

**Common rules.** Every object is a CBOR map in the ADR-003 profile; the
decoder accepts exactly the keys below (unknown key: refused) and never
normalises. `v` = 1 is read first: another value is `protocol_mismatch`,
never a downgrade. A signed object carries `sig` (64 bytes); its signing
message is `SHA-256(domain ‖ CBOR of the map without sig)`, signed with
BIP-340 by the npub named below (the auxiliary randomness is fresh; the
vectors use all-zero bytes so that their bytes repeat). A receiver checks,
in this order: CBOR and shape (`cbor`, `protocol_mismatch`, `shape`,
`text`, `too_large`) → signatures, nested cards first (`signature`) → time
(`expired`, `future`). Times are seconds since the Unix epoch. Private keys
(`k` of an Invitation, `ka`) and the Destination keys `s`, `c` must not be
all zero. **Every X25519 public key** — the client keys `kb` and the `k` of
`transport.offer` and `transport.rotate`, and the type-4 LeaseSet keys in
`x` — must be **usable**: its top bit clear and not of small order (X25519
with it gives the all-zero result; libsodium's blocklist of seven values).
Refused as `shape` (WP3 author's review, 2026-12-18): i2pd refuses such a
key, and `inim-els` refuses to build a LeaseSet holding one, so a single
bad key from a stranger accepted through a link or from any group member
would take down the LeaseSet of a whole lane (ADR-025 A3, E8).

**Compact Destination** `d` (not versioned): `{s, c, p}` — `s` Ed25519
signing key (32), `c` the identity's X25519 key (32), `p` the padding block
(32). The 391-byte Destination is `c ‖ p×7 ‖ p×3 ‖ s ‖ 05 00 04 00 07 00
04` (KEY certificate: sig type 7, crypto type 4), as `inim-i2cp`'s
`LocalKeys` builds it; its hash is SHA-256 of those bytes; its b33 has flags
`0x04` (client auth), sig type 7, blinded type 11; its key-ring id is
`SHA-256(00 07 ‖ s)`.

**LeaseSet keys** `x` (`ecies_static_pub[]`): an array of 1 … 4 entries
`[enc_type, key]`, `enc_type` ≤ 65 535 and strictly ascending, `key` 32
bytes; type 4 (ECIES-X25519) must be there and be a usable X25519 public
key. Keys of other types (not all zero) are carried and ignored.

| Object (domain) | Keys | Rules |
|---|---|---|
| **ContactCard** (`INIM/card/v1`) | `v`, `n` npub (32), `d`, `x`, `f`?, `t` created_at, `sig` | signer `n`; `f`: 1 … 16 feature names of 1 … 32 bytes `[a-z0-9._-]`, strictly ascending, absent when none (none are defined in v1; unknown ones are ignored); refused when `t` > now + 600 s (`future`) |
| **Invitation** (`INIM/invite/v1`) | `v`, `m` mode (0 once, 1 link), `n` npub (32), `i` id (16), `d`, `x`, `k` client-auth key `ik`/`lk` (32), `e` expires_at?, `h` policy (0 ask, 1 auto-accept), `nm` name?, `sig` | signer `n`; once: `e` required, refused (`future`) when `e` > now + 7 days + 60 s; link: `h` = 0; expired when now > `e` + 60 s; at most 1 024 bytes (`too_large`, checked before decoding) |
| **Box request** (`INIM/box-request/v1`, ADR-024 "The format (frozen)", 2026-12-23) | the fields of a one-time Invitation without `m`, `h` and a signature of their own, with `t`, name, note and extensions | signer `n`, over the npub of the box's owner as well; `e` at most 365 days after `t`, instead of the 7 days of an Invitation that is handed out; vectors `box.v1.json` |
| **`ENROLL_REQ` body** (`INIM/enroll-req/v1`) | `v`, `i` id (16), `n` inviter npub (32), `dh` hash of the enrollment/link Destination (32), `c` the invitee's card, `kb` kBA_pub (32, a usable X25519 key), `ka` kAB_priv (32), `kp` KeyPackage (1 … 4 096 bytes), `r` nonce (16), `t` created_at, `nm` name?, `nt` note?, `sig` | signer: `c`'s npub (the card is verified first); refused when `t` > now + 600 s |
| **`ENROLL_RESP` body** (`INIM/enroll-resp/v1`) | `v`, `i` id (16), `n` inviter npub (32), `q` SHA-256 of the request body bytes (32), `s` result (0 accepted, 1 consumed, 2 expired), `c` card (only with `s` = 0), `o`? the `kb` of the inviter's own open request to the invitee (only with `s` = 0; a usable X25519 key; added 2026-12-22, patch D4 note 1), `sig` | signer `n`; `c`'s npub = `n` |
| `inim.transport.rotate.v1` | `v`, `s` (0 new key, 1 applied), `q` seq (≥ 1), `k` new client key (32, only with `s` = 0) | inside MLS, no signature of its own; `k` a usable X25519 key |
| `inim.transport.offer.v1` | `v`, `to` target npub (32), `k` client key for the target's lane (32), `c` the sender's card | the card's signature; the node checks its npub is the MLS sender; `k` a usable X25519 key |
| `inim.card.update.v1` | `v`, `c` the new card | as above |

App payloads go into the Marmot app event's content as base64url without
padding (at most 4 096 characters).

**Text fields** (owner decision 2026-12-18; `inim_wire::text`): one rule for
the Invitation's `nm`, the request's `nm` and `nt` and, from WP4 patch B1,
the profile fields of §5.4. Length in Unicode scalar values: a name 1 … 64
(≤ 256 bytes UTF-8), a note 1 … 256 (≤ 1 024 bytes); an empty text is left
out, never sent. Refused code points: C0 controls U+0000 … U+001F (a note
keeps U+000A, the line feed), DEL U+007F, C1 controls U+0080 … U+009F,
U+2028 and U+2029 (line and paragraph separators: a second line break, and
U+2029 ends a bidi paragraph that display isolation cannot hold), and the
bidi controls U+061C, U+200E, U+200F, U+202A … U+202E, U+2066 … U+2069.
ZWJ and ZWNJ (U+200D, U+200C) stay (emoji sequences, Persian and Indic
scripts). **Hidden text** a person does not see but a language model reads
(WP3 author's review, 2026-12-18; agents read notes, §10.5): tag characters
U+E0000 … U+E007F ("ASCII smuggling") are refused, except inside the three
subdivision flags Unicode recommends — U+1F3F4, the tags of `gbeng`,
`gbsct` or `gbwls`, then U+E007F (England, Scotland, Wales) — so no emoji a
user can type is lost; a variation selector (U+FE00 … U+FE0F, U+E0100 …
U+E01EF) directly after another one is refused (chains of selectors hide
bytes after an emoji), while one selector — VS16 of an emoji, an
ideographic variant in a Japanese name — stays. The sender's cleaning
removes tag characters outside those flags and every selector that
directly follows another. The sender's core removes refused code points before it signs
(keyboards for right-to-left scripts insert U+200F themselves); a receiver
refuses a request or invitation that still holds one (dropped, counted). A
received profile (§5.4) with one is ignored, as §5.4 ignores any invalid
profile; a pasted kind-0 of the own npub with one is cleaned and re-signed
on import with a fresh `created_at`, so that INIM receivers do not ignore
the owner's profile. Display: marked unverified, direction isolated (FSI …
PDI, or `unicode-bidi: isolate`), links never made active, untrusted text
for agents (§10.5).

**Invitation URI**: `inim://i/` and base64url (RFC 4648 §5) without padding
of the Invitation's CBOR. Strict: the exact lower-case prefix, only the
alphabet, no `=`, no other character (spaces and line breaks included), a
length that is not 1 mod 4, zero unused bits in the last character (one
text per byte string), at most 1 366 characters (`too_large`). A one-time
invitation is about 340 bytes, about 460 characters (row N6 records the
exact sizes).

**SAS** (step 9): the first 8 bytes of
`SHA-256("INIM/sas/v1" ‖ CBOR [id, inviter npub, invitee npub, hash of the
inviter's lane, hash of the invitee's lane, kBA_pub])` (an array of six byte
strings) as a big-endian integer, modulo 10⁶, shown as six digits with
leading zeros.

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

## Implementation notes (patch B1)

Phase 4 WP4 patch B1, 2026-12-18: one-time invitations on both sides in
`inim-node` (`node/enroll.rs`, migration `0004`), driven through the actions
and events of ADR-025 on the simulated network (rows EN1 … EN9 of
[p4-test-matrix.md](../plans/p4-test-matrix.md)). What the text above left
open, or what the implementation showed:

1. **The enrollment Destination also takes the `ACK`s of its own
   responses** (corrected 2026-12-18). "Accepts `ENROLL_REQ` only" would
   drop the invitee's acknowledgement of `ENROLL_RESP` (step 6), on which
   step 7 waits. It takes `ENROLL_REQ` from anyone and an `ACK` only from a
   Destination it has a response outstanding to; everything else is
   dropped and counted. At a lane, the enrollment Destination of a request
   sent from that lane is heard before it is a contact, for `ENROLL_RESP`
   and the `ACK` of the request only. Enrollment frames travel in their own
   frame layer keyed by (local Destination, remote Destination), every
   attempt a Datagram2 (§7.4).
2. **The inviter acknowledges a valid request at once** (step 4): it puts
   `kAB_priv` from the verified request into the key ring of the enrollment
   Destination (A5) in the transaction that stores the request, so that it
   can acknowledge it (the invitee's retries stop, state `requested
   (acknowledged)`) and later answer it from there. A request with an
   invalid KeyPackage is dropped unacknowledged; one from an existing
   contact is dropped (its own core refuses such an invitation); at most 8
   requests are kept per invitation.
3. **The accepted response waits for its lane's E3** (step 5, ADR-025
   decision 4): not only for a new lane — for the client-list version that
   holds `kBA_pub` in any lane, so that the invitee's first lookup of the
   inviter's lane finds its key. The response is built and stored with the
   acceptance and sent unchanged on every attempt and after a restart.
4. **The cleanup (step 8) at the acknowledgement of the response:** `ik`
   leaves the list then. A request that arrives between acceptance and
   cleanup is answered `consumed`; one after the cleanup cannot reach the
   enrollment Destination any more (its key is off the list) and ends
   `rejected (timeout)` at its bootstrap expiry, like any unanswered
   request; a request still pending (`ask`) when its invitation expires is
   answered `expired`. The enrollment Destination closes 10 min after
   nothing of it is unsettled.
5. **Invitee:** `imported` is the preview (nothing stored); using the
   invitation stores the request, the keys, the KeyPackage and the
   placement in one transaction (`requested`). The enrollment Destination
   stays in the lane's allowlist and key ring until 60 s after the
   enrollment ended (the last `ACK` leaves first) or until the bootstrap
   expiry. The enrollment KeyPackage is recorded as issued to the inviter
   once the inviter is a contact, so that the Welcome consumes it like any
   other (p3-binding §5); otherwise it is deleted.
6. **Inviter, an unacknowledged acceptance:** a response never
   acknowledged by the end of the requester's bootstrap window (invitation
   expiry + 1 h + 60 s) is rolled back: the contact, its keys and its
   lane entries are removed.
7. **Restarts:** every state above is persisted before its effect leaves
   the core; after a start each side resumes (requests and answers sent
   again, an auto-accept request persisted before a crash accepted, an
   accepted response waits for E3 again, a group created but not recorded
   is found by its owed Welcome or as the live 1:1 group, a missed join
   found). Verified at six crash points and five restarts between steps
   (row EN6).
8. **Not yet:** the bootstrap key's expiry and rotation (step 10) come
   with patch C — until then the bootstrap key stays (expiring it without
   rotation would cut the contact); the public link with patch B2. (Patch
   C1 brought both: see its implementation notes.)

## Implementation notes (patch B2)

Phase 4 WP4 patch B2, 2026-12-19: the public link, its queue and limits,
the blocklist and the revocation of a contact's access in `inim-node`
(`node/links.rs`, `node/revoke.rs`, migration `0005`), on the simulated
network (rows LK1 … LK6 of [p4-test-matrix.md](../plans/p4-test-matrix.md)).
What the text above left open, or what the implementation showed:

1. **One request row per (link, npub), in the inviter's states.** A queued
   request is `pending`; from the acceptance on it follows the one-time
   inviter's states (`accepted` → `delivered` → `welcomed` →
   `established`, or `failed` when rolled back), the requester's side is
   the one-time invitee's unchanged. `rejected`, `blocked` and `expired`
   of the state machine above are deletions: nothing of the request is
   kept. A rolled-back (`failed`) request leaves room for a new one from
   the same npub.
2. **The checks on arrival, in order:** the checks every request gets
   (≤ 4 fragments, CBOR, signatures, time, inviter, binding to this
   Destination, the router-proven sender equals the card's lane, not the
   own npub), then the **blocklist** (also at the enrollment Destination),
   the link id, the link active and not past its expiry, the request not
   older than 14 days (`created_at`), a duplicate (acknowledged again while
   pending or accepted) or a replacement (only a newer `created_at` replaces
   a pending request; an older one is dropped), an existing contact, the
   hourly limit, the queue cap. Only then is the request stored, its
   `kAB_priv` given to the link Destination (A5) and acknowledged.
   Dropped requests are not acknowledged and do not count against the
   hourly limit (it counts what entered the queue: 20 in any 3 600 s);
   the requester retries until its own 14 days.
3. **Full validation on acceptance:** the KeyPackage is checked by the
   engine (as in step 4) only when the owner accepts; an invalid one
   deletes the request and the acceptance is refused. A request is
   accepted no later than its own 14 days; an accepted response not
   acknowledged by then (+ 60 s) is rolled back as in note 6.
4. **The link Destination's state:** its client list is `lk_pub` alone;
   it is open (A1, its full state) while the link is active or an accepted
   request waits for its answer, and closed (A2) otherwise; its keys stay
   while a request of it is pending or accepted and are deleted with the
   last one (`link_out.local_id` becomes NULL). An expired link ends like
   a revoked one. Its queue changes are an event with the number waiting
   (`LinkRequests`), not one per request.
5. **One request per owner at a time** (as for one-time invitations): a
   requester whose request waits — also one the owner rejected in silence —
   cannot use another link of the same owner until it ends (14 days, or
   by blocking the owner).
6. **Block** puts the npub on the blocklist and, in this order: deletes its
   pending requests (and their credentials), rolls back an accepted one
   whose response is not acknowledged, closes an unsent answer, ends my own
   requests to it (`EnrollmentFailed` `blocked`, my lane restored), and
   revokes its access if it is a contact. A block persisted just before a
   crash is carried out after the start. Using an invitation of a blocked
   npub is refused. Unblock removes the entry only.
7. **Revocation of a contact** (spec §7.9 B, `Node::revoke_contact`, also
   used by block): one transaction removes the contact from its lane
   (`peer_lane`, `peer_auth` → `blocked`), raises the lane's versions and
   persists the revocation (`revocations`, B.5); then A4, A6 and A3 in
   this order; nothing more is sent to the contact (as `set_access`
   `false`). The typed result follows ADR-025: `applied` = E4 and E9 in,
   `sessions_closed` = their sum (one E4 answers every allowlist version up
   to its own; its count goes to the newest revocation it answers),
   `router_confirmed` = applied and E3 for the client list without the key,
   `failed` = an E8 for one of its actions (final). After a start the
   lane's full state leaves the contact out and A6 of a revocation not yet
   answered goes out again. Calling it again for a revoked contact changes
   nothing. A revoked contact enrolled again is allowed again (ADR-021
   item 8).

## Implementation notes (patch C1)

Phase 4 WP4 patch C1, 2026-12-19: step 10 and the end of an unrotated
bootstrap key in `inim-node` (`node/rotation.rs`, `db/rotate.rs`,
migration `0006`), on the simulated network (rows RT1 … RT5 of
[p4-test-matrix.md](../plans/p4-test-matrix.md)). What the text above left
open, or what the implementation showed:

1. **Who rotates.** Only `kAB` crossed the network (in the request); `kBA`'s
   private half never leaves the invitee. So the inviter — the one-time
   inviter or the link owner, the holder of `kAB` — rotates, right when its
   1:1 group is established (the Welcome's delivery), not within the hour.
   The protocol itself is symmetric (any contact may replace its own client
   key on my lane with a growing `seq`); only the inviter starts one by
   itself. `rotated` of the state machines above is the rotation's row
   (table `rotation`, one per contact and direction), not a state of the
   invitation or request row, which stays `established`.
2. **Order (ADR-025 "Capacity of a lane").** The holder stores `kAB'` (its
   row `sent`), then sends `NewKey` with `kAB'_pub` and `seq` 1. The owner
   checks the key (usable, not its own LeaseSet key, not another contact's
   key on that lane), then in one transaction replaces the contact's client
   key and raises the lane's client-list version (its row `waiting` for
   that version), then emits A3. After E3 for that version or a newer one
   it sends `Applied` and stores `confirmed`. The holder, on `Applied` for
   its `seq`, stores `kAB'` as its credential (row `done`, the private key
   no longer in the row) and emits A5. Both bootstrap windows end there.
   Until the A5, the holder's new lookups of the owner's lane fail; that is
   the window rows RT1 … RT4 bound.
3. **Only in their 1:1 group.** `rotate` has no recipient field, so a
   payload counts only in a group whose members are exactly the two, from
   a contact; anything else is dropped and counted (`rotate_not_one_to_one`,
   `rotate_not_contact`, `rotate_invalid`, `rotate_bad_key`,
   `rotate_key_in_use`, `rotate_stale`, `rotate_applied_unexpected`). A
   repeated `NewKey` is a duplicate; once confirmed, the owner answers it
   with `Applied` again, which the holder ignores.
4. **Crash safety.** An incoming rotation payload is queued (table
   `app_inbox`) during the projection and handled after it, then deleted;
   the handler is idempotent by `seq`, so a crash at any point handles it
   again. After a start: a rotation not begun is begun, a `NewKey` that never
   left goes out again (its own message row is missing), the queue is
   handled; the start's state resync (A3, A5) carries the rest.
5. **E8.** An E8 for the owner's A3 of the new key (it carries the version)
   brings a newer client-list version after a backoff (3 s, doubling, at
   most 10 min). An E8 for an A5 on a lane within 30 s of a rotation's A5
   there brings that A5 again after the same backoff: E8 names no remote,
   and the transport answers an action at once. Both are held in memory;
   a start's resync replaces them. **Known gap** (the first expert, after
   C1): the transport carries out an A5 given while its router is down
   only after reconnecting (on the stand 20–40 s plus up to 10 s), so the
   router's refusal can come later than 30 s; the node then takes the
   holder as switched while the router keeps the old key, and once the
   LeaseSet cache expires (up to 10 min) the holder no longer reaches the
   owner's lane. Owner decision 2026-12-20: E8 gets `remote` (A5: the
   remote's hash; A6: `remote_hash`; A7: the target; else none), ADR-025
   amended with WP3 patch 2; the node matches a refused A5 by it, whenever
   it comes, in WP4 patch D (with an RT4 case for it) — done in patch D1
   (its note 3; the 30-second rule is gone).
6. **An unrotated bootstrap key** (spec §6.5 step 8): at the end of its
   window (the invitation's expiry + 1 h; for a link the request's 14 days)
   the owner removes it from its list (A3), stores its row `expired` with
   `seq` 0 and emits `BootstrapExpired`. The contact stays a contact; its
   allowlist entry stays (this is not a revocation): the owner still
   reaches the holder, the holder no longer reaches the owner. The holder
   emits `RotationOverdue` once, `EXPIRY_SKEW_S` later, keeps its
   credential and keeps sending its `NewKey`; a `NewKey` that reaches the
   owner later is still taken (`seq` > 0).

## Implementation notes (patch C2)

Phase 4 WP4 patch C2, 2026-12-20: the migration path of `card.update`
(spec §6.5 "Destination migration") and `transport.offer` with its policy
(spec §6.6 Tier A, the Phase 4 part) in `inim-node` (`node/card.rs`,
`node/offer.rs`, `db/offer.rs`, migration `0007`), on the simulated network
(rows CU1 … CU5 and OF1 … OF6 of
[p4-test-matrix.md](../plans/p4-test-matrix.md)). What the text above and
§6.5, §6.6 left open, or what the implementation showed:

1. **Migrating a lane** (the sending side). `migrate_lane(n)` moves lane
   `n` to a new Destination: new signing and identity keys, the **same
   LeaseSet key** (each contact's router admits the lane by that static
   key, F-4, so the contacts' routers still let it in) and a new
   `LocalId` (ADR-025: an id is never reused; A2 for the old one, A1 … A5
   for the new one). Refused while anything is in flight on the lane
   (`lane_busy`: an invitation or a request not settled, a revocation, a
   rotation sent or waiting, an offer outstanding, cards of a previous
   migration not sent). One transaction stores the new row (the old row's
   references moved to it) and, per peer placed in the lane, a card owed
   (`card_update_out`); then the new Destination comes up and the cards go
   out: in the 1:1 group as `card.update`, or, to a peer met by an offer
   (no 1:1 group), as an offer with my existing credential's public half
   in a group we share. The new cards are dated past every card of the old
   Destination (now + 1 s, and past the lane's previous migration), so two
   migrations in one second still give strictly newer cards. Crash point
   `LaneAfterMigrated`; after a start the owed cards go out.
2. **An unknown Destination** (the receiving side). Only at a lane with a
   contact placed in it, whose router admits a sender only by those
   contacts' static keys: a sender no contact is bound to may deliver an
   unfragmented `EVENT` of a group message whose frame id is its message's;
   the engine takes it (MLS authenticates the sender, a duplicate is a
   duplicate); at most `UNKNOWN_EVENTS_PER_MIN` (30) a minute per lane;
   **nothing is acknowledged** until a `card.update` binds the sender, so
   the migrated side's frame layer sends again and the copy after the
   binding is acknowledged. Every other frame from it is dropped and
   counted. At a lane with no contact (a Phase 3 lane, a lane with only an
   offer in it) an unknown Destination is dropped before parsing, as
   before (Phase 3 row B3).
3. **`card.update` rules.** It takes effect only from a contact, in our 1:1
   group (the payload has no recipient field, as `rotate`), signed for the
   sender's npub and within time, **strictly newer** than the card held,
   naming a Destination that is neither mine nor another contact's; a
   newer card with the same Destination and statics changes nothing. Each
   refusal is counted (`card_update_invalid`, `_wrong_npub`,
   `_not_contact`, `_not_one_to_one`, `_not_newer`, `_own_dest`,
   `_dest_in_use`, `_unchanged`). Its effect, in one transaction: the
   contact's `peer_auth` hash and stored card, and the allowlist version of
   its lane when the statics changed; then A4 (statics changed), A6 for the
   old remote, A5 for the new one with the same credential, and what waited
   for the contact goes out.
4. **Offers** (spec §6.6 Tier A steps 1 and 3). When I see in a group a
   member I cannot reach (no contact, no Phase 3 peer), not blocked,
   revoked or refused, I place it in a lane (ADR-023: an outstanding offer
   counts in a lane's load and keeps an extra lane open), make a credential
   for its lane, store it (`group_offer_out`) and send in that group
   `transport.offer {to, k, c}`: `k` the credential's public half (for its
   client list), `c` my card for the lane I placed it in. The policy is the
   profile's setting `offers.policy` (`settings`): `auto` takes offers,
   **`ask` (the default) holds them** for the user (`OfferRequest`, once
   per member; `pending_offers`, `accept_offer`, `refuse_offer`), `never`
   sends none and takes none. When I hold its accepted offer and mine, one
   transaction makes it a peer of my lane — its `k` on my client list, its
   card's statics on my allowlist, my credential for its lane, its
   `peer_auth` binding — then A3, A4, A5. Each side completes on its own;
   a refusal is not sent (the refusing side lists no key, and stops
   offering to that member). An agent sets `auto`; the default does not
   depend on the account kind in Phase 4.
5. **The relay** (spec §6.6 step 2, only this part of §6.8). The sender of
   an offer cannot reach its target. A member that reaches the target, on
   seeing an offer from Y to M, sends M the group `EVENT`s Y itself sent it
   in the last 10 minutes (at most 128 kept), each once and as they were:
   the engine's message id is not the frame's, so the offer's frame is
   found by its sender. Only on an offer and only to its `to`; the general
   forwarding of §6.8 is not part of Phase 4. A relay lives in memory (8
   attempts); a lost one is covered by the sender: an unanswered offer goes
   out again after 10 min, doubling, at most once a day, while we share a
   group, and a peer that offers again has not got my offer and gets it
   again (`offer_repeat_answered`). Two limits since 2026-12-30 (found by
   the first expert): none to a peer heard on its lane in the last minute,
   which has my offer (`offer_repeat_known`), and one in five minutes at
   most, kept in memory (`offer_repeat_too_soon`). An answer is an offer
   like any other: to a peer that has mine already it looked like a repeat,
   and two such peers answered each other's answers with no end (row OF8).
6. **Offer rules.** Dropped and counted: not a payload, a bad signature or
   time (`offer_invalid`), another npub's card (`offer_wrong_npub`), from a
   blocked member (`offer_blocked`), a revoked contact (`offer_revoked`),
   under `never` (`offer_refused_policy`), from a member refused before
   (`offer_refused_before`), a key that is my own LeaseSet key
   (`offer_bad_key`) or on a list of mine (`offer_key_in_use`), a card
   naming my own Destination or another contact's (`offer_own_dest`,
   `offer_dest_in_use`), from a contact with another key or a Phase 3 peer
   (`offer_known`; from a peer met by offers, see note 8). An offer to
   another member is not handled at all but relayed (note 5). From a
   contact with the key I hold for it: its card (a migration, note 1), or,
   unchanged, a repeat (note 5).
7. **Crash safety.** An offer or `card.update` payload is queued in
   `app_inbox` during the projection, as `rotate` (C1 note 4). Crash points
   `OfferAfterPersisted` (my offer stored, not sent: after a start it goes
   out with the same app event id, the card's signature randomness being
   derived from the key and its time) and `OfferAfterCompleted` (the peer
   stored, nothing emitted: the start's resync). Migration `0007`: tables
   `group_offer_out`, `group_offer_in`, `card_update_out` (names keep clear
   of the rejoin offers of ADR-021).

8. **The end of an unanswered offer** (patch C2b, found by the first
   expert after C2 was delivered: an offer had no end, so its lane slot and
   an extra lane were held for ever). An offer of mine unanswered
   `OFFER_LIFETIME_S` (14 days, a link request's lifetime) after the first
   one expires: its row goes with the lane slot and the private key, the
   member is listed in `group_offer_expired` (migration `0008`) and gets no
   new offer from me while listed — not on a change of a group's members,
   not at a start — and `OfferExpired` is emitted. It leaves the list when I
   make it a fresh offer: its own offer reached me, or the user accepted its
   held offer. Offers held for the user do not expire: one can be accepted
   late, even after the sender's expired. Then the sender, having discarded
   that key, answers with a fresh offer and a new key; so a peer met by
   offers (no invitation) that offers another key with a newer card, after
   the checks of a new offer, replaces the key and card I hold for it (A3;
   A4 when the statics changed; A6 for the old remote and A5 for the new one
   when the Destination changed; `offer_key_replaced`). A contact made by
   enrollment changes its key only by `rotate` (C1). When an offer ends
   (expired, no group shared any more, refused) the lanes are synchronised
   at once: an idle node's next wake does not include the periodic lane
   check, so a lane that held only that offer would otherwise wait.

## Implementation notes (patch D1)

Phase 4 WP4 patch D1, 2026-12-21, verified by CI run of record 50733391188
(commit `ae99a3c`): two owner decisions of 2026-12-20 in
`inim-node` (`node/enroll.rs`, `node/rotation.rs`, `node/dests.rs`,
`node/revoke.rs`; no migration), on the simulated network (rows RQ1 and
RF1, and the amendments of EN7 and RT4, of
[p4-test-matrix.md](../plans/p4-test-matrix.md)). Patch D2 brings the
stand scenarios.

1. **A request waits for its lane's E3** (step 3 as amended). A requester
   (one-time invitation or link) sends `ENROLL_REQ` only after E3 for the
   client-list version of its lane that holds `kAB_pub` (step 2), as the
   inviter's `ENROLL_RESP` already waits for the version that holds
   `kBA_pub` (step 5). Before, a request could reach the inviter while the
   requester's LeaseSet did not list `kAB_pub` yet, and the inviter's
   answer and Welcome were looked up with a key off the list until the
   publication. The version waited for is kept in memory; after a start
   the request waits for the lane's first E3 since the start (the start's
   A3 publishes the stored list, which holds `kAB_pub`). Once it leaves,
   the frame layer sends it again as before.
2. **A refused A3 that an enrollment waits for** goes out again as a newer
   client-list version after the backoff of a rotation (C1 note 5: 3 s,
   doubling, at most 10 min): the requester's A3 that holds `kAB_pub` and
   the inviter's accepting A3 that holds `kBA_pub` (`enroll_retry`,
   `enroll_a3_again`). Before, only a rotation's refused A3 came again; an
   enrollment waited for an E3 that never came, to its bootstrap expiry.
3. **A refused A5 is matched by its remote** (ADR-025 E8 `remote`): when
   the Destination's desired state (the credentials a start would hand out
   for it) holds one for the remote E8 names, the node hands that A5 out
   again, with the credential held then, after the same backoff, whenever
   the E8 comes — after a reconnection to the router too. That is every
   A5, not only a rotation's: a peer's of a lane (made by enrollment or met
   by an offer; after a start, a migration, a rotation), an invitation's I
   used (for the inviter's enrollment or link Destination), a claim's at my
   enrollment or link Destination (`a5_retry`, `a5_again`;
   `rotation_retry`, `rotation_a5_again` for a rotated credential). The
   30-second rule of C1 note 5 is gone. An E8 for an A5 that names no
   remote the Destination holds a credential for changes nothing
   (`refused_a5_unmatched`), and one whose credential went meanwhile is not
   sent again. Until the A5 is taken, a send to that remote gets E8
   `UnknownRemote` and the frame layer sends it again.
4. **A refused A6 fails only its revocation:** with E8's remote, the
   revocation whose credential it was (`remote_hash`) is `failed`, not every
   revocation pending on that lane (B2 note 7: `failed` = an E8 for one of
   its actions). An E8 for A3 or A4 fails, as before, each revocation
   whose version it covers.

## Implementation notes (patch D3)

Phase 4 WP4 patch D3, 2026-12-21: five changes in `inim-node`
(`node/hello.rs`, `node/dests.rs`, `node/enroll.rs`, `node/links.rs`,
`node/card.rs`, `link.rs`) and migration `0009`, agreed between the two
experts after patch D2 and its finding 2 and reworked after the first
expert ran the preliminary D3 on his stand (p4-results D3 finding 10), on
the simulated network (rows HL1 … HL4, IR1, MG1, MG2 of
[p4-test-matrix.md](../plans/p4-test-matrix.md); the simulated network gains
a restart of a node's router, `bounce`, an optional model of a router that
keeps a stale ECIES session, and an optional model of i2pd's limit on New
Sessions).

1. **`HELLO` when a lane opens** (spec §6.3's `HELLO`: versions `[1]`, no
   features, max frame 6 571). A lane that opened — at the node's start
   (also an unlock in `inimd`), or again after the transport reported it
   down (E5 down: the router restarted, or the connection to it was lost) —
   is a new Destination at the router with no ECIES session, while a
   contact's router may still hold a session with its static key and send
   on it, unread, until that session ends (i2pd replaces it on a New Session
   only when it is older than 120 s, `ECIESX25519_RESTART_TIMEOUT`; i2pd
   still hands the New Session's payload up when it keeps the old session,
   so the `HELLO` itself arrives). After such a lane's first E3 each contact
   placed in it (made by enrollment or met by offers; not a refused or
   revoked one, nor a Phase 3 peer authorized by hash) that has not been
   heard on the lane since it opened is cold again (note 6), every frame
   waiting for it is due at once with its retries anew, and it is owed a
   `HELLO`; a contact heard since then reaches the new lane, and its reset
   would end a session that works while the lane's side of it lives on —
   up to two minutes without delivery (p4-results D3 finding 12). The
   `HELLO`s go one every 250 ms for the whole node
   (`HELLO_GAP_MS`, the cold gap: the contacts of one lane answer about
   that far apart, each answer a New Session at the lane; a start with eight
   full lanes, 624 contacts, takes about 2.6 minutes). A `HELLO` is a frame
   of the frame layer that goes first in its contact's queue and heads its
   retries: sent again after 3, 6, 12, 24 s (± 20 %) until the contact
   acknowledges it (`ACK` RECEIVED of its frame id), until the contact is
   heard on the lane after it opened, or five attempts (`HELLO_ATTEMPTS`).
   Not after other E3s, and not for a lane opened for a placement or a
   migration (nobody holds a session with it). Memory only. An E5 down that
   the router's refusal of a LeaseSet causes (the connection and its
   sessions stay) also brings `HELLO`s, needless and harmless.
   **What contacts learn** (owner decision of 2026-12-21, accepted): a
   `HELLO` tells the contacts of a lane when it opened — a start, an
   unlock, a restart of the router — more precisely than the lane's new
   LeaseSet, which those same contacts read, already does; nobody else
   learns it.
   *Added 2026-12-25 (Phase 5 patch 3, the first expert's finding 1 with
   WP6):* **the two ends of an enrollment under way** say `HELLO` to each
   other too, by the same rules, over the enrollment's frame layer: the
   asker's lane that opened to the enrollment or link Destination its request
   went to, that Destination to the lanes whose requests have their answer,
   the yes or the refusal, and not its `ACK`. Without it a yes given just before a
   crash was known to have arrived only after two to four minutes. A `HELLO`
   counts there only from a Destination this device still holds the
   credential of an open request for; anyone else gets no word and causes no
   reset. **Who still waits for the user's decision is told nothing** when
   this device starts: that `HELLO` leaves only just ahead of the answer. A
   link is public, and whoever asked by one could else watch when its owner's
   device starts for as long as the owner does not answer. A sender's five
   attempts are given up only after the time they took at the old pace (93 s
   less the jitter; ADR-021 item 13).
   *Changed 2026-12-27 (Phase 5 patch 5; ADR-021 item 16):* the `HELLO`s leave
   **when the lane is open** (E5) and not when its list has been read back
   (E3), which takes half a minute after a start; the list is on its way to the
   floodfills by then. The contact's router drops the session and the list of
   before and looks for the new one. If it does not find it yet its answer goes
   nowhere; so at the first E3 whoever has not been heard since the lane opened
   is owed a `HELLO` once more, 5 s after the first at the earliest
   (`HELLO_RESET_MIN_MS`: sooner it would bring no reset), and not at all when
   the first left less than a second before. **A request of mine that has not
   arrived yet** says nothing at E5: at an inviter that has not heard of this
   device a `HELLO` means nothing. Measured: a contact's text is there 0.7 to
   3 s after the start for lists that a floodfill has within 2 s of the
   opening, and 0.5 s after the list is read back otherwise (rows HL5, HL6).
2. **The reset a `HELLO` brings.** On a `HELLO` from a contact of the lane
   it came to, for which it holds a credential, the node hands, for that
   lane, A6 for the contact's lane
   (fork patch 0001: the router ends its sessions with the contact's
   statics and evicts its LeaseSet) and then A5 with each credential its
   desired state holds for that remote; the contact is cold again (note 6),
   every frame waiting for it is due at once with its retries anew, and the
   `HELLO` is acknowledged. The transport runs a Destination's actions in
   order, each state action after the router's answer to the one before
   (ADR-025 decision 4), so the `ACK` and the frames leave after the A5, on
   a new session, after one new lookup, one datagram per 250 ms until the
   contact answers. At most one reset in 5 s per contact
   (`HELLO_RESET_MIN_MS`): a `HELLO` with a new frame id within 5 s of a
   reset is neither taken nor acknowledged (`hello_limited`), so its retry
   after them resets, unless the contact heard from the node meanwhile and
   stopped; a retry of the `HELLO` that reset (its frame id) is only
   acknowledged (`hello_repeat`). Against a duplicated or misused `HELLO`;
   two runs of one contact are further apart (its restart and its lane's
   E3), so a restart's `HELLO` is never held back — a minute, as first
   agreed, held back the second of two restarts within a minute on the
   stand (p4-results D3 finding 9). A `HELLO` from anyone else changes
   nothing and is not answered (from an unknown Destination only an `EVENT`
   is taken, patch C2). The reset is not a revocation: its A6's answer —
   E9, or E8 naming that remote — is taken by the reset
   (`hello_reset_cleared`, `hello_reset_refused`) and never by a revocation
   of the same contact started before it came (B2's revocations match
   answers by `remote_hash`); a refused reset A5 goes out again by D1 note
   3. A contact that did not restart loses its live session, and its next
   send starts a new one: harmless.
   *Added 2026-12-25 (Phase 5 patch 3; p4-results D3 findings 9 and 12):* the
   5 s double with every reset that follows, to 5 minutes at most
   (`HELLO_RESET_MAX_MS`), and are 5 s again after an hour without one. A
   contact, or a faulty copy of INIM, that says `HELLO` without end took a
   new session and a new lookup every 5 s before.
3. **`revoke_invitation(id)`** for a one-time invitation of mine. Only an
   `outstanding` one (`not_outstanding` otherwise: an accepted request
   consumed it; `unknown_invitation` for an id I never made). It ends as an
   expiry does: settled `expired`, its secret gone, its key `ik` off the
   enrollment Destination's list (A3), each request waiting for my decision
   answered `expired` (`ENROLL_RESP` has no other answer for it), a later
   request too if it still finds the Destination; no `InvitationExpired`.
   Migration `0009` (`invite_revoked`) keeps the time of the revocation, so
   `invitation_state` says `revoked`, also after a start; the row of
   `invite_out` keeps `expired` and every rule of an expiry holds for it.
   The enrollment Destination closes `ENROLL_CLOSE_S` after the last of its
   invitations settled, as before.
4. **A migration no longer waits for an unanswered offer or link request**
   (patch D2 finding 2: such an offer held a lane up to 14 days). Still
   refused (`lane_busy`): a one-time request in flight (the inviter keeps
   my request with my card, and another request of mine for it is a
   conflict there), an accepted request whose answer is on its way, a
   claim, a revocation, a rotation, a previous migration's cards. In the
   migration's transaction an unanswered offer of the lane (`group_offer_out`)
   is stamped with the new card's time, and each unanswered request of mine
   to a public link (`requested` or `acknowledged`) is rebuilt: my card for
   the new Destination, `created_at` the new card's time, a new nonce, the
   same invitation, keys, KeyPackage, name and note, signed again, state
   `requested`. Then the offer goes out at once with the new card (a member
   holding it takes the newer one; one that already made me its peer takes
   it as a card update, C2 note 1), and the request leaves from the new
   Destination after E3 of its list holding `kAB_pub` (D1 note 1); the old
   request's frames, from the closed Destination, are dropped. The link
   takes the newer request in place of the pending one (B2), with A6 for the
   old remote and A5 for the new one. After a crash the stored offer and
   request go out as a start sends them.
5. **A link takes a newer request in place of an accepted one** whose answer
   has not been taken, from the same npub, created later and from another
   Destination: the requester's lane moved, and the answer went to the old
   Destination. The acceptance is rolled back as one never answered
   (`EnrollmentFailed`, reason `request_replaced`: the contact row, the
   lane's keys, the credentials go) and the new request is queued, for the
   owner to decide again. Any other request from an npub whose request was
   accepted is a conflict, as before. (Since patch D4 note 4 any newer
   request does this, from the same Destination and through another
   invitation or link too.)
6. **One datagram per 250 ms to a cold peer, whatever it carries**
   (`link.rs`). i2pd takes a New Session at a Destination only when more
   than 200 ms passed since the last one it took there, from any sender
   (`INCOMING_SESSIONS_MINIMAL_INTERVAL`, a strict `>`, Garlic.cpp), and
   drops the others ("Incoming sessions come too often"). Until a peer's
   router answers, every datagram to it is a New Session there. Before D3
   the gap held only between frame units and only while one was in flight,
   and `ACK`s and other control frames (`KP_RESP`, an enrollment pair's
   `ACK`s) left at once: the preliminary D3's `HELLO` left in the same
   instant as another datagram and was dropped on the first expert's stand
   (p4-results D3 finding 10). Now every datagram of the frame layer to a
   cold peer — a frame unit, an `ACK`, a control frame — leaves at least
   `COLD_GAP_MS` after the previous one; control datagrams go before the
   frame units, to a warm peer at once. `COLD_GAP_MS` is 250 ms (was 200:
   with i2pd's strict `>` and the tunnels' jitter, exactly 200 ms lost
   every second unit whenever a gap narrowed). A peer is cold from the
   node's start until a datagram of it arrives, and again when its session
   is new: after its `HELLO` reset it (note 2) and after a lane it is placed
   in opened (note 1).

## Implementation notes (patch D4)

Phase 4 WP4 patch D4, 2026-12-22: two people who ask each other at the same
time, a request its sender has given up, and a contact whose access was
revoked, in `inim-node` (`node/enroll.rs`, `node/links.rs`, `node/card.rs`)
and one optional key of `ENROLL_RESP` (`inim-wire`), on the simulated network
(rows CR1 … CR9, RV1 of [p4-test-matrix.md](../plans/p4-test-matrix.md)). The
first fault was found by the first expert reviewing ADR-024 (discovery by npub
makes two people who look for each other the common case): each accepted the
other's request, each answer then failed on the contact that was already
there (`peer_lane.npub`), and neither side got a group or got out of it. He
also found the order in which the first form of note 1 hung.

1. **Both may accept; the smaller npub's invitation decides.** An answer
   `accepted` to my request whose inviter is a contact already:
   - if I accepted a request of that inviter whose answer is not
     acknowledged yet, and the **inviter's npub is smaller than mine** (bytes
     compared in order) **or the inviter has given that request up** (below),
     my acceptance is rolled back (as an acceptance never taken, note 8 of
     patch B1, but no `EnrollmentFailed`, and a one-time invitation stays
     `consumed`), then the answer is taken as usual;
   - otherwise the answer is dropped and **not** acknowledged: my acceptance
     goes on, or the contact is made.

   No group is lost by the rollback: the inviter creates it only once its
   answer is acknowledged (step 7). The two sides cannot decide differently.
   The node with the smaller npub decides alone and in one transaction:
   either it takes the other's answer, and then accepts no request of a
   contact; or it accepts the other's request, and then drops the other's
   answers while that acceptance lives. The other node only follows: it
   rolls back when an answer reaches it, which exists only in the second
   case. No message is added and no timer is needed. If the smaller side's
   answer never arrives, its acceptance ends as any untaken one does and the
   other's answer is taken then.

   **A request given up.** That holds only while the larger side still takes
   the answer to the request the smaller one accepted. If it has given that
   request up (blocked and unblocked the inviter; the withdrawal of a search,
   ADR-024), its lane admits the inviter's enrollment address no more and the
   request's KeyPackage is gone: the smaller side's answer reaches nobody,
   and the larger side's is dropped until the acceptance ends (an hour after
   the invitation's expiry, 14 days for a link). Only the larger side knows.
   So an acceptance names, under `o`, the client key `kb` of its sender's own
   open request to the receiver, if there is one, and I keep my acceptance
   against a larger npub only if `o` names the request I accepted. Again
   only one side rolls back: a node has at most one open request to an npub
   and starts none while it holds an acceptance of that npub
   (`already_contact`), so one that leaves `o` out takes no answer of mine
   later. A request that `o` does name can still end before my answer comes:
   by its time, and my acceptance of it ends with it; or by a block, which
   ends the other's acceptance as well. (The withdrawal of a search will
   have to wait while an acceptance of that npub is open.) The `kb` and not
   a hash of the request, because a lane migration rebuilds an open link
   request with the same keys (patch D3 note 4).

   *Not taken:* the first expert's proposal that a request given up counts
   again once its sender accepts the other's. Its KeyPackage's private keys
   were deleted, its lane may be closed by then, and both would have to be
   kept for a request the user has withdrawn.
2. **Asking is consent.** While a request of mine to an npub is open, a
   request of that npub (to a one-time invitation or a public link) is
   accepted without a decision, whichever came first; one already waiting is
   accepted when I use an invitation of its sender. The user chose this npub
   as a contact; its request is signed by it. A request of anybody else
   waits as before. The blocklist, the KeyPackage checks, the queue limits
   of a link and the eight-lane cap apply unchanged.
3. **What the contact leaves behind is settled when it is established:** an
   open request of mine to the contact ends and reads `established` (no
   event; its key leaves the lane's list, its KeyPackage is deleted), a
   request of the contact that still waits for me (it found no free lane) is
   deleted. Repeated after a restart. `enrollment_requests` never lists a
   request of a contact, and accepting one is refused (`already_contact`).
4. **Of the requests of one npub only the newest counts.** A node has at most
   one open request to an npub, so a request with a later `created_at`,
   through whatever invitation or link of mine, means that the earlier one
   was given up: if it waits for a decision it is deleted, if it was accepted
   and its answer is not acknowledged, the acceptance is rolled back
   (`EnrollmentFailed`, reason `request_replaced`); the new request is
   handled as any other. Before, two requests of one person stood in the
   list, and after an acceptance the new one was dropped
   (`enroll_already_contact`) until the acceptance ended. An older request
   that arrives after a newer one is dropped (`enroll_stale_request`,
   `link_stale_request`). The requester's `created_at` is later than its last
   request to that npub even within one second. A request that is not taken
   ends nothing: at an invitation the KeyPackage is checked first, at a link
   the checks of B2 come first, the hourly rate among them.
5. **A public link can be asked again.** `use_invitation` with a link I have
   used before did nothing and said nothing, whatever had become of that
   request (rejected or never answered for 14 days, given up, the contact
   removed since). Now a new request takes the ended one's place; the link's
   owner takes a newer request also when the earlier one had made a contact
   that is none any more. While a request is open or the inviter is a
   contact, the call still changes nothing. A one-time invitation takes one
   request of mine (B1): asked again it is refused, `invitation_used`. A
   contact removed before its enrollment was established no longer blocks
   the next request to it (`enrollment_pending`).
6. **One credential per Destination, whoever needs it.** The key ring holds
   one credential for a remote. Two requests of one person through two
   one-time invitations share both ends, my lane and the inviter's
   enrollment Destination; when the first ended (answered `consumed` or
   `expired` and forgotten a minute later at the requester; its answer
   acknowledged or given up at the inviter) its A6 took away the credential
   the second needs, and the second waited, its answer or the `ACK` of it
   refused (E8 `UnknownRemote`), until a restart. Now the end of a request
   leaves the ring the credential of the newest one still live between the
   two (`release_remote`).
7. **A revoked contact is refused by the node too.** B2 left it to the
   router's allowlist (F-4) to keep a revoked contact out of a lane; a
   datagram that came through all the same, from a Destination no contact
   has, was taken for a contact's new Destination (note on `card.update`,
   patch C2) and its `EVENT` given to the engine: the texts of a revoked, and
   of a blocked, contact would have been stored and shown. The router does
   let them through in one case until fork patch 0024 (p4-results D4
   finding 2). The node now drops every datagram from a Destination a contact
   had when it was revoked, before parsing it, and every `EVENT` of the 1:1
   group with a revoked contact, whatever Destination it comes from
   (`dropped_revoked`).

Left open, for discovery by npub (patch D10), where it becomes common: a
contact that only one side removed. The other still has it as a contact and
drops its new request (`enroll_already_contact`); both must remove the
contact before they can meet again. (Closed by note 5 of patch D10.)

## Implementation notes (patch D10)

Phase 4 WP4 patch D10.1, 2026-12-23: a person found by npub
([ADR-024](ADR-024-discovery-by-npub.md), second edition) in `inim-node`
(`node/search.rs`, `node/request_box.rs`, `keeper.rs`, migration `0010`) and
`inim-wire` (`request_box`), on the simulated network (rows BF1, BF2, BK1 …
BK4, BX1 … BX16, CR10 of [p4-test-matrix.md](../plans/p4-test-matrix.md)).
What it changes for enrollment:

1. **An invitation for one person.** The invitation in a box request is an
   ordinary one-time invitation, `auto_accept`, stored with the npub it is
   for (`box_search`). A request of any other npub is dropped and counted
   (`enroll_not_for_requester`), not acknowledged. It lives as long as the
   request, up to 365 days, has a limit of its own (32) and is not among the
   invitations to hand out. The enrollment Destination stays open as long.
2. **Looking for somebody is consent**, as an open request is (note 2 of
   patch D4): a request of that person, at an invitation, a link or in my
   box, is accepted without a decision; a search for a person whose request
   waits already accepts it. The contact, made whichever way, ends the
   search.
3. **The person looked for may ask again**, as at a link: a newer request for
   the same invitation takes the place of an earlier one whose answer it
   never got, and the invitation is open to it again. That is needed because
   a KeyPackage lives 30 days and a request up to a year: an owner that
   accepted while the seeker was away **makes its request anew with a fresh
   KeyPackage** once the old one has less than 5 days left
   (`enroll_request_renewed`; the same invitation, card and keys). Without it
   a seeker back after a month refused every retry (`enroll_kp_expired`) and
   the two never met. For the same reason such a request does not hold up a
   lane migration: it is rebuilt with the new card.
4. **A request later than the card I hold: its sender has me no more** (the
   first expert, 2026-12-23, who found the hole this closes). A node asks
   nothing of a person it holds as a contact or has accepted, and the card in
   a request or an answer is signed by the same clock as a request. So the
   request of a contact, at an invitation, a link or in the box, says what
   became of that contact, without a new field:

   | The request of a contact | What is done |
   |---|---|
   | not later than the last thing that contact signed for me (its card, or the request I accepted) | dropped, as before: an old copy, a cell somebody brought back |
   | later, the enrollment not finished | what was begun goes, on either side, with a group nobody wrote to; the request is taken **without a question**: both had agreed |
   | later, the contact established | listed with `again`: "asks to be added again"; the user decides (note 5) |

   Before, the second case hung for good: Alice asks Bob by his link, he
   accepts, she takes the answer; he thinks better of it before the group is
   made (blocks and unblocks her) and asks her by her link: she holds him as
   a contact and dropped his request without a word. The same held with the
   group made and its Welcome not arrived, and for an answer that was under
   way. An acceptance whose answer is not acknowledged is D4's case (its
   note 4), unchanged: rolled back, the new request shown.

   The mirror of it on the side that receives an answer: one whose card is
   older than the request of the same inviter that I accepted is dropped,
   not acknowledged (`enroll_resp_given_up`): it gave that answer up.

   What keeps the rule from misfiring:
   - everything I sign for a person is later than what I signed for it
     before, also within one second, and my card in an answer is not older
     than my own request to it (else a request a second ahead reads as
     written after I accepted);
   - a request is neither made anew (note 3) nor rebuilt for a lane migration
     while the person asked is a contact: the migration waits (`lane_busy`);
   - one can look for a person beside an open request to it, so a request in
     the box proves less when its sender asked me otherwise too: an
     enrollment begun less than 2 minutes ago goes on, and an established
     contact is asked about only if the request was written after I placed
     it in its lane.
5. **A contact that asks to be added again** (a new device with the same
   nsec, or it removed me). Until I accept, nothing changes: it stays a
   contact, texts to it are taken. Accepting revokes the old access in the
   order of §7.9 B (A4, A6, A3) and then takes the request as any other, also
   from the very Destination that was just revoked. After a crash in between
   the request still waits. Rejecting is remembered by the request's time:
   that one and older ones do not come up again, a newer one asks again. One
   request per person is listed, the newest, whatever ways it came
   (`asked_again`, `box_request`). What the application must say:
   - **"This is a new acquaintance: compare the safety number again."** The
     same request comes from whoever stole that person's nsec. The number is
     another (the ids, the keys and maybe the addresses are), and a mark
     "compared" belongs to the enrollment, never to the npub;
   - the price of a yes: the device that person had loses access, and the
     conversation so far is only read from then on;
   - before the decision: what I write to the old conversation probably does
     not arrive.

   The old device's place in groups is not taken away by this: Phase 8.

   **The other side of it** (added 2026-12-27, Phase 5 patch 5): the one who
   asks still has the other as a contact, for it was removed there. An
   invitation, a link and a search for a contact are refused
   (`already_contact`) unless the user says *again*
   (`Node::use_invitation_again`, `Node::search_again`). **Nothing changes
   until the other says yes**: contact and conversation stay as they are, texts
   go on. The yes replaces them, the old access first, in the same order as
   above. Refused, or never answered: nothing was lost. The word is kept with
   the request (`invite_in.again`, `box_search.again`) and used up by the
   contact it makes. If the other asks meanwhile, that is no question any more:
   both want it. If the other had not removed me, it is asked with
   `again`, and a no leaves both with what they had. After a start the request
   goes on as any other; it never replaces a contact made in the meantime. An
   agent of the API cannot say it. Rows AA1 … AA7.
6. **Removing a contact ends its enrollment too.** `revoke_contact` while an
   enrollment was not finished left it running: an answer still went out, a
   group was made with a person that is no contact, and its Welcome went out
   again with the next enrollment, to a KeyPackage that was gone. Now it ends
   with the contact, on either side.
7. **Which group is the enrollment's.** After a crash the group of an
   enrollment was looked for among the groups shared with that person; with a
   person met before, that found the old one. The groups shared when an
   enrollment begins are remembered (`group_before`) and left out. Since
   Phase 5 patch 2b the group is noted when it is made (`conversation`), and
   the one of before is closed with the old access (p5-plan, §6).
8. **What a crash leaves.** A cell's place is stored before the record leaves
   and forgotten after it was read back as gone, so an ended search is wiped
   at the next start whatever interrupted it.

Left open: two contacts that both move their lane (`migrate_lane`) while they
do not hear each other (patch C2's `card.update` goes to the address the other
no longer has). Neither finds the other, and each still reads as a contact;
they remove each other and look for each other by npub.

## Destination migration (lost device)

An unknown Destination may only deliver MLS-protected `EVENT` frames; a
`card.update` from a known leaf updates `peer_auth` and the allowlist of the
lane the peer is placed in; everything else is dropped. Implemented in
patch C2 ([notes 1 … 3](#implementation-notes-patch-c2)): only at a lane
with a contact in it, at most 30 such `EVENT`s a minute, none acknowledged
before the binding, `card.update` only in the 1:1 group.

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
Criteria in the Phase 4 matrix before the first run. The formats above:
rows N1 … N7 (WP4 patch A; AC-T-01 at the object level). One-time
invitations on the simulated network: rows EN1 … EN9 (WP4 patch B1; D01,
D02, AC-T-02, AC-T-03 on the simulated network and the simulated part of
AC-T-04, owner decision D10). The public link, blocklist and revocation:
rows LK1 … LK6 (patch B2). Rotation and the end of an unrotated bootstrap
key: rows RT1 … RT5 (patch C1; D04 and AC-T-05 close on the stand). The
migration path and `transport.offer`: rows CU1 … CU5 and OF1 … OF6 (patch
C2), OF7 (patch C2b); D06 and AC-T-10 close on the stand. Two people who ask
each other at once, a request given up, a link asked again and a revoked
contact the router lets through: rows CR1 … CR9, RV1 (patch D4). A person
found by npub, an enrollment given up under way and a contact that asks to be
added again: rows BX1 … BX16, CR10 (patch D10).

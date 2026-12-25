# Phase 3 — Marmot over a simulated transport: design

Lane L3, `crates/` only. Spec v0.12 §13 Phase 3: the INIM I2P binding
(ADR-021) over an in-process transport; KeyPackages; 1:1 and group creation;
Welcome / commit / application messages; profiles (§5.4); persistence with the
store-of-record split (ADR-007 D); convergence under injected delay,
duplication and partition; crash injection around send, ingest and ACK;
vectors against the engine's conformance vectors. Register AC-P3-D01…D09.
Criteria: [p3-test-matrix.md](p3-test-matrix.md), fixed before the first run.

This document decides ADR-021's open items 1, 3, 4, 5 and 6 (item 2 was
decided by E-10) and the Phase 3 parts of ADR-003 and ADR-005. Inputs:
E-0 ([e0-results.md](e0-results.md)), E-3 / ADR-002 (datagram-first), E-10
([e10-results.md](e10-results.md), frame size 6 571 B), the Marmot spec at
`487afcd1` (`transports/README.md` checklist, `foundation/application-messages.md`,
`foundation/conformance.md`, `protocol-core/retained-history.md`), MDK `v0.23.0`.

## 1. Shape of the code

```
inim-cbor   (exists)  deterministic CBOR (ADR-003 profile)
inim-wire   (new)     frames §6.3: codec, type registry, bodies, ids,
                      fragmentation and reassembly, size limits. No engine,
                      no I/O; MSRV 1.90; fuzzable.
inim-mls    (exists)  engine binding + host contract H1–H5 (ADR-007);
                      gains the EVENT mapping and receiver-side ids.
inim-node   (new)     the sans-IO node: frame layer (outbox from the engine's
                      fanouts, retry, pacing, ACK levels, selective
                      retransmit), KeyPackage exchange, groups, delivered
                      messages, profiles. Feature `sim`: the in-process
                      network with fault injection used by the tests.
inim-core   (exists)  owns the INIM database schema: migration 0002 adds the
                      Phase 3 tables.
```

**Sans-IO.** A node is a state machine: `on_datagram(from, bytes, now)` and
`on_tick(now)` return what to send and when to wake next; nothing in it
blocks, sleeps or opens sockets. The engine is synchronous already. Phase 4
puts the same node behind the daemon (tokio, I2CP, the real
`I2pTransport`, §7.10); Phase 3 drives it from a deterministic simulated
network with virtual time, so every fault run is reproducible from its seed.

**Peers.** A node knows its peers as `(npub, Destination hash)` pairs in the
INIM database (`peer_auth`, spec §9.1). Phase 4 fills it through Enrollment; Phase 3 tests
fill it directly. A frame from a Destination that is not a peer is dropped
before parsing (§7.6). Fanout endpoints stay member ids
(`inim-member:<hex>`, E-0); the node resolves the Destination when it sends,
so a member's Destination can change without touching frozen fanouts.

## 2. Frames (ADR-021 item 1; ADR-003 registry)

Every datagram payload is one frame, a CBOR map in the ADR-003 profile:

| Key | Value | Spec §6.3 |
|---|---|---|
| `v` | wire version, `1` | `v` |
| `t` | frame type (table below) | `t` |
| `id` | 16 bytes | `id` |
| `fr` | `[index, count]`, only on fragments | `frag` |
| `b` | body bytes | `body` |

Type codes: `HELLO` 1, `EVENT` 2, `ACK` 3, `KP_FETCH` 4, `KP_RESP` 5,
`SYNC_REQ` 6, `SYNC_RESP` 7, `ENROLL_REQ` 8, `ENROLL_RESP` 9, `PING` 10,
`OFFER_STATE` 11 (added 2026-12-16, §12), `RECOVERY` 12 (added 2026-12-16, §13);
reserved for relays (§19) 32–36 (`MAILBOX_PUT`, `MAILBOX_GET`, `MAILBOX_ACK`,
`KP_PUBLISH`, `KP_LOOKUP`) and for hubs 48–50 (`HUB_JOIN`, `HUB_EVENT`,
`HUB_SYNC`). Phase 3 sends `EVENT`, `ACK`, `KP_FETCH`, `KP_RESP`, `PING`,
`OFFER_STATE` and `RECOVERY`; it encodes and decodes all twelve defined
types. A frame with another `v` is
refused with `protocol_mismatch` (no downgrade, §12); an unknown or reserved
type is dropped and counted.

**EVENT body** — one transport message of the binding, CBOR map:
`k` = 0 group message / 1 Welcome; `g` = the group delivery address
(the MLS group id; only for `k` = 0); `m` = for a Welcome the MLS
Welcome bytes, for a group message the MLS message wrapped under its epoch:
`nonce(12) ‖ ChaCha20-Poly1305(key, nonce, mls, "inim/i2p/group-wrap/v1")` with key = the epoch's `MLS-Exporter("marmot", "group-event", 32)` (the key the engine gives every peeler) and nonce = the first 12 bytes of `SHA-256("inim/i2p/group-wrap/nonce/v1" ‖ key ‖ mls)`. A receiver that has not adopted that epoch's branch cannot open
it; the engine then keeps the message (`TransportDeferred`, not ACKed) and
tries it again against its candidate branches (the peeler contract; added
2026-12-15, results finding 1).

**Ids are recomputed by the receiver, never trusted from the wire.**
- group message: `SHA-256("INIM/i2p/msg/v1" ‖ u64be(len m) ‖ m)` over the
  wrapped bytes (as E-0);
- Welcome: `SHA-256("INIM/i2p/welcome/v1" ‖ u64be(32) ‖ recipient ‖ u64be(len m) ‖ m)`,
  recipient = the receiver's own account id. (E-0 also hashed the sender's
  local id, which the receiver cannot know; dropped.)
- The frame id of an `EVENT` is the first 16 bytes of that transport id. A
  receiver that reassembles a body whose recomputed id does not start with
  the frame id drops it without `ACK` (a mixed-up or corrupted fragment set
  never reaches the engine). The same MLS message sent by another member
  later (catch-up, Phase 8) has the same id and is deduplicated.
- Control frames (`KP_FETCH`, `PING`, `HELLO`) take a random id; a retry
  reuses it (§8.3).

Bodies of the other types are in `inim-wire` (`ACK` §3, `KP_*` §4; `HELLO`:
versions, features, max frame size; `PING`: empty; `OFFER_STATE` §12:
`{w, n, s}` or `{w}`; `RECOVERY` §13: `{g, r, x, k, …}`). Nothing in a frame names
a sender, conversation or content (§6.3): the group delivery address is the
only conversation-linked datum, visible only to authorized peers inside I2P.

## 3. Size and fragmentation (ADR-021 item 2, decided by E-10)

- **No datagram above 6 571 bytes leaves the node** (the frame size of
  record, n\* = 7 tunnel messages, valid for a Datagram2 retry as well). The
  check sits in the send path, before the transport; above it the router may
  drop silently while reporting success (E-10), so it is never relied on.
- A frame whose encoding exceeds 6 571 B is fragmented: the `EVENT` body is
  cut into pieces, every fragment carries the same `id` and `fr`. At most
  **64 fragments** per frame (≈ 418 KB of body: a Welcome for about 1 200
  members); a larger body is refused with `frame_too_large`. A bundled
  LeaseSet (+≈ 760 B) only makes one datagram take 8 tunnel messages; no
  margin is reserved for it (E-10).
- Reassembly: per (peer, frame id), at most 8 frames in progress per peer and
  4 MiB in total, 120 s after the last fragment; anything else is dropped and
  counted. Fragments are deduplicated by index.

## 4. ACK levels and confirmation (ADR-021 item 3)

*Amended 2026-12-24 by ADR-021 item 11 (Phase 5 patch 1,
[p5-plan.md](p5-plan.md) §4): DELIVERED of an application message means that
it is stored; a whole frame held unopened is answered with RECEIVED without
`f`, which confirms a commit too; new level 2, UNREADABLE. The text below is
Phase 3's.*

`ACK` body: a list of entries `{i: frame id, l: level, f?: [fragment indices]}`
and an optional diagnostic `d: [epoch, 8 bytes]`.

- **RECEIVED** (`l` = 0): the receiver holds these fragments (sent per
  fragment, for selective retransmit). Also the answer to a `PING`.
- **DELIVERED** (`l` = 1): `ingest` / `join_welcome` returned for the whole
  frame — the engine committed it (H3). Sent again for every duplicate.
- **H2 confirms on DELIVERED only**, from the first recipient; RECEIVED never
  confirms a commit.
- The diagnostic is `[epoch, first 8 bytes of SHA-256("INIM/epoch-diag/v1" ‖
  exporter("marmot/group-event"))]` of the receiver's group after ingest; a
  sender that sees another value at the same epoch counts `epoch_mismatch`
  (§6.7 "ACK diagnostics"). It reveals nothing about the key.
- ACKs are not acknowledged; a lost ACK leads to a retry, which leads to a
  new ACK (§8.3).

## 5. KeyPackages without relays (ADR-021 item 4; spec §6.4)

- `KP_FETCH` (empty body) from an authorized peer; `KP_RESP`
  `{q: request id, k: KeyPackage bytes}` or `{q, e: error code}`.
- **Per peer**: the responder issues a fresh KeyPackage for that peer and
  records `(peer, request id, KeyPackage hash, bytes)` in `kp_issued`. The same
  request id gets the same KeyPackage (idempotent retry); at most **2**
  unconsumed KeyPackages per peer — a further request gets the newest
  unconsumed one again (since 2026-12-24, ADR-021 item 12: the one given out
  longest ago, and none that a Welcome came for). A peer never sees a
  KeyPackage issued to another.
- The requester accepts a KeyPackage only if its credential identity equals
  the peer's npub, it is a Current-profile KeyPackage advertising the
  current capabilities, and it is unexpired; otherwise `kp_invalid` and it
  asks again. The engine re-validates everything (account proof included)
  when the KeyPackage is used.
- Consumption: when a Welcome made from a KeyPackage is joined, the engine
  consumes its private material; the issuer's record is marked consumed. An
  issued KeyPackage not consumed within its lifetime is deleted
  (`delete_key_package`).
- Never published: KeyPackage bytes go only into `KP_RESP` (and, Phase 4,
  `ENROLL_REQ`) to the peer they were issued to.
- INIM's KeyPackages advertise only the components INIM implements
  (`0x8001`, `0x8003`, `0x800c` and the leaf-only `0x8009`), never `0x8004`;
  a group that requires the Nostr routing component therefore cannot add an
  INIM member, and INIM never joins one (`relay_list_not_inim`, AC-T-23).

## 6. Delivery: retry, pacing, give-up (ADR-021 item 5)

The engine's frozen fanout (H1) is the outbox: it holds the bytes, the
per-target status, attempt count and last attempt time. The node adds no
outbox table; per-fragment progress lives in memory (after a restart every
outstanding target gets all fragments again).

| Rule | Value | Source |
|---|---|---|
| First retry | 3 s after the attempt | E-3, E-10 retry |
| Backoff | ×2 per attempt, ±20 % jitter (deterministic from message id, target, attempt), cap 10 min | §8.3 |
| Datagram kind | first attempt Datagram3, first retry Datagram2, then alternating | ADR-002 |
| Cold peer (no frame received from it since start) | one unit in flight, ≥ 200 ms between units, until its first ACK | E-3 New Session limit |
| Warm peer | up to 8 units in flight | E-3 window |
| Selective retransmit | a retry resends only fragments not RECEIVED | §6.3 |
| Silent peer (nothing heard from it since its oldest waiting frame's last attempt) | no frame is retried to it ahead of that frame (other retries wait for that frame's and go after it, in send order); when it is heard again, every waiting frame is resent at once in send order | §8.3; results finding 1, case B |
| Secondary targets | after the first ACK the others are retried for 14 days (`sync_window`, §6.8), then abandoned (`abandon_secondary_targets`) | §6.8 |
| Member left the group | its targets of application messages are abandoned; a commit keeps them until `sync_window` (D07 finding 9c) | ADR-021 |
| `KP_FETCH` | retried on the same schedule; gives up after 6 attempts with `kp_unavailable` | — |
| Our router refuses a member (`MessageStatus` 5) or the core revokes it | application messages to it end (also unacknowledged earlier ones); commits and owed Welcomes wait unsent, no attempts spent, ended only by `sync_window`, and go out in send order when it is allowed again; every other member refused → `AccessRevoked` at once | ADR-021 item 8 |

Added 2026-12-24 (ADR-021 item 11): the order window over a group's messages
to one peer; a retry of an older frame goes ahead of a newer frame's first
attempt; a frame the peer holds unopened is asked about with one unit every
30 s to 10 min.

The same day, item 12 (Phase 5 patch 2): a silent peer is asked with two units
at a time instead of everything that waits (rows "Silent peer", "Backoff"); a
`KP_FETCH` for an invitation or a founding goes on until it is answered or
withdrawn; a commit's secondary targets are abandoned after 14 days only for
members that left or are refused; an attempt is noted when a unit leaves.

Since 2026-12-25 (ADR-021 item 13, Phase 5 patch 3) the first six rows of the
table hold for a peer whose round trip is not known yet. Then the wait follows
the round trip, the window goes from 12 to 64 units, a unit that later ones
have overtaken goes again at once, `ACK`s are put together (§4), and giving up
takes the attempts and the time they took by this table.

Retry is required even without loss: E-10's run of record lost one `ACK`
(169/170) with every unit delivered.

## 7. Store of record (ADR-007 D, refined)

The **engine** database keeps MLS state, the frozen fanouts (outbox),
inbound transport records for convergence (bounded by the engine's retained
history) and the durable event outbox. It is not a chat history: the
engine releases retained records (Marmot `retained-history.md`).

The **INIM** database (migration 0002) keeps what belongs to the
application and is not engine state:

| Table | Holds | Key |
|---|---|---|
| `peer_auth` | npub ↔ Destination hash, state (credential labels: Phase 4) | npub |
| `kp_issued` | KeyPackages issued per peer (§5) | (peer, request id) |
| `messages` | delivered Marmot app payloads (chat kind 9 and other kinds), author, epoch, state `delivered` / `invalidated` | MLS message id (unique), app event id |
| `profiles` | newest valid kind-0 event per npub (§5.4) | npub |
| `petnames` | local names, never shared | npub |
| `offer_issued` (migration 0003) | Welcomes of own invites with the commit each came from, and the offer state sent for it (`current` / `withdrawn`, `seq`) (§12) | Welcome transport id |
| `offer_seen` (migration 0003) | the newest state an author sent for a Welcome it sent us (§12) | Welcome transport id |

This corrects spec §9.1 ("no INIM `messages` table"): the delivered payloads
are the application's, the engine does not keep them. The projection (H3)
writes `messages` / `profiles` idempotently by message id and only then
deletes the events (`MessageReceived`, `GroupJoined`) from the engine's
durable outbox. An `AppMessageInvalidated` event (a branch lost after
delivery) marks the row `invalidated`; at restart rows still `delivered`
whose engine record is `EpochInvalidated` are marked too.

Group status shown to the user/agent: engine lifecycle `Unrecoverable` →
`FORKED` (sending halts; recovered as §13 says); `Recovering` → `recovering`
(the engine repairs it and queues sends meanwhile); else `ok`.

## 8. Profiles (§5.4; formats for ADR-005)

- The profile is a NIP-01 kind-0 event signed by the npub; content JSON with
  `name` (≤ 64 characters), `display_name` (≤ 64), `about` (≤ 256), INIM's
  `automated` (bool). Every other field is dropped; event ≤ 2 048 bytes.
- In MLS it travels as a Marmot app event of **kind 30078** (NIP-78
  application data) with tag `["d", "inim.profile.v1"]`; content = the
  signed kind-0 event JSON. INIM's other app payloads (`transport.offer`,
  `transport.rotate`, `card.update`, read receipts) take the same kind with
  their own `d` tag (`inim.<name>.v1`): one kind, no collision with kinds
  Marmot allocates; ADR-003 keeps the registry.
- Receiving: accepted only if the kind-0 signature verifies, its pubkey is
  the MLS-authenticated sender, it is within limits and newer than the stored
  one; otherwise ignored (counted, never an error to the sender).
- Sending: after a 1:1 group is established and on every change; into groups
  per setting (default on).
- Display: petname if set; else the self-declared name marked unverified,
  always with a short npub fingerprint (first 8 hex of the x-only key, grouped
  4+4); two contacts with the same name both show fingerprints.
- Import: a pasted kind-0 event of the own npub is verified, its allowed
  fields kept; editing re-signs it.

## 9. Welcome delivery

Welcomes travel raw in an `EVENT` (`k` = 1) inside the authenticated I2P
session (E-0); no inbox seal. This corrects spec §5.1 and §6.2, which still
mention a sealer (kept available for hubs, Phase 12).

## 10. Conformance (ADR-021 item 6)

- **Binding byte vectors**: `crates/inim-wire/vectors/wire.v1.json` — every
  frame type, `EVENT` bodies, ids, fragmentation of a fixed body, `ACK` and
  `KP_*` bodies, and malformed inputs with their refusal; produced by the
  Rust code, checked by an independent Python decoder
  (`crates/ci/wire-vectors.py`).
- **Account identity proofs**: the BIP-340 test vectors (sign with the given
  aux randomness, verify) against the k256 code INIM signs proofs with; the
  engine accepts INIM KeyPackages' proofs and refuses a KeyPackage whose proof
  is for another key.
- **Marmot app events**: the spec's canonical example (kind 1210, id
  `126e4707…`) reproduced byte for byte.
- **Engine conformance snapshots** (`conformance.md`, the engine's
  `conformance_group_snapshot`, test feature only): after every Phase 3
  scenario all members' snapshots are equal — the engine's own definition of
  "the same canonical protocol state".
- **MDK portable vectors**: of the 37 at `v0.23.0`, those that run under the
  Current profile without multi-device (`current-profile-required-set/v1`)
  are replayed over INIM's binding; the others use the legacy profile (debug
  only, not INIM's) or account devices (Phase 13+). Listed in the results.
- The Marmot transport checklist is answered in `docs/transport-i2p.md`.
- **Marmot byte vectors (AC-T-22, added 2026-12-16).** MDK `v0.23.0` has
  no byte vectors for KeyPackages, Welcomes, group messages or account
  proofs: its vector rules keep OpenMLS protocol bytes out of fixtures
  (`cgka-conformance-simulator/vectors/AGENTS.md`), and its byte fixtures
  are the Nostr routing component and the NIP-59 Welcome wrap, neither of
  which INIM uses. So AC-T-22 is verified by three rows:
  - **X5, account proofs:** the Marmot spec's account-identity-proof v2
    signing vector (`app-components/account-identity-proof-v2.md` at
    `487afcd1`, component `0x8009`, the only byte vector of the spec for
    INIM's profile) through the code INIM proves accounts with: MDK's proof
    event, INIM's signer (BIP-340 with all-zero auxiliary randomness, as the
    vector) — the event, id, signature and 104-byte component data byte for
    byte; changed inputs are refused.
  - **X6, the MLS layer:** the RFC 9420 interop vectors
    (mlswg/mls-implementations) that the OpenMLS revision locked in
    `Cargo.lock` carries, read by that revision's own vector tests for the
    mandatory suite `0x0001` (every INIM group's): serialization of
    KeyPackages, Welcomes, GroupInfo, public and private messages, Welcome
    processing, message protection, passive clients joining from a Welcome
    and following commits, key schedule, secret tree, tree operations. CI
    step `MLS interop vectors` (`crates/ci/mls-vectors.sh`, 15 tests).
  - **X7, INIM's own objects:** a KeyPackage from `KP_RESP`, the Welcome
    made from it, a commit and an application message (opened from their
    group wrap) are decoded by an RFC 9420 reader written for the test
    (§2.1.2 vectors, §6 framing, §7.2 LeafNode, §10 KeyPackage, §12.4.3.1
    Welcome) and checked: suite `0x0001`, credential = the account's raw
    key, leaf and KeyPackage signatures (`SignWithLabel`), the `0x8009`
    proof by the v2 rules rebuilt from the spec text, `0x8009` advertised
    and `0x8004` not, the Welcome's one secret names that KeyPackage's
    `KeyPackageRef`, the commit a `public_message` and the application
    message a `private_message` of the group's epoch, each object consumed
    exactly.

## 11. What Phase 3 does not do

Enrollment, Cards, Invitations (Phase 4); I2CP and real routers (Phase 4);
catch-up `SYNC_*` and gossip (Phase 8); hubs (Phase 12); the agent API
(Phase 6). `FORKED` and its recovery (AC-T-17) are §13 (added 2026-12-16;
the test forces `Unrecoverable` by removing a retained anchor).

## 12. Own work superseded by branch selection (added 2026-12-15)

When two admins commit in the same epoch on opposite sides of a partition,
the engine selects one branch (convergence.md); the other side's commits and
messages leave the selected branch. The engine decides and reports; the node
does what MDK's own runtime does (`marmot-session`, `marmot-app` invite
recovery), with `KP_FETCH` in place of relay directories:

| Case | Engine | Node |
|---|---|---|
| Own message on the losing branch | its record becomes `ConvergenceDeferred` (terminal: `EpochInvalidated`, then `AppMessageInvalidated` by transport id) | each own row keeps the transport id it went out under (`messages.wire_id`; a queued send gets it when the engine regenerates it); after each branch change (`CommitRolledBack`, `GroupStateInvalidated`, `GroupStateRevalidated`) the node reads its own rows' engine records: off the branch → `invalidated` (`MessageInvalidated`), back on it → `sent` (`MessageRestored`) |
| Own rename, component edit, removal that lost | `reissue_superseded_own_commit` re-queues it if still valid, else `Conflict` / `AlreadySatisfied` | calls it on `GroupStateInvalidated` (and from stored state at maintenance, for a missed event); `ChangeSuperseded {kind, outcome}` to the app; a re-queued change goes out at the next scheduler tick |
| Own invite that lost | `ReinviteRequired`: the parked Welcome consumed the KeyPackages; a durable recovery record with a bounded lookup schedule (5 s … 24 h, 8 attempts) | `KP_FETCH` to each invitee not on the canonical roster, then `reissue_invite_with_key_packages`; `ChangeSuperseded` with `Reissued` or, when the schedule is spent, `Abandoned` |
| Invitee whose copy came from the lost invite | the re-issued invite's Welcome is a replacement for a held copy: stored as a rejoin offer, refused to the caller; replacement only on explicit consent | ACKs it (stored), `RejoinOffered {group, welcome_id, welcomer, epoch}`; `confirm_rejoin` (the user's consent) installs the new copy, `decline_rejoin` refuses it. That copy never was on the selected branch, so the rows sent and received on it (from its install epoch, stored before the consent) become `invalidated` |
| Welcome ACK after its invite lost | the Welcome is not owed any more (held, owed again if its branch is selected again) | the ACK changes nothing (`welcome_ack_not_owed`), no `WelcomeDelivered` |

A rejoin needs the user: MDK never replaces an active copy on an epoch
number or an admin's say-so (`invitation-recovery.md`), and neither does
INIM.

**The offer follows its author's selection** (added 2026-12-16; results
finding 9a, ADR-021 item 9). A Welcome means "current" when it is sent: MDK
releases it only while the commit it came from is on the selected branch.
Branch selection can turn again (later witnesses can change it inside the
rewind horizon), and then the offer is stale: consenting to it would replace
a copy that is on the selected branch with one that is not (V1 seed 1012).
MDK does not withdraw a delivered Welcome, so INIM tells the invitee:

- **Author.** The node tracks every Welcome of its invites with the commit it
  came from (`offer_issued`). After each branch change and epoch change it
  reads that commit's record: `Processed` → `current`; held as a candidate
  (`ConvergenceDeferred`), `EpochInvalidated`, failed or released →
  `withdrawn`; not confirmed yet → no change. On a change `seq` grows by one
  and `OFFER_STATE {w, n: seq, s}` goes to the invitee, retried until its
  `ACK` (a newer state replaces one still waiting). A query `{w}` from that
  invitee is answered with the stored state.
- **Invitee.** It keeps an author's state of a Welcome only if `n` is above
  the one held (a Welcome with no state stands at `current`, 0), so a late or
  duplicated older frame changes nothing. An offer whose own author said
  `withdrawn` is not listed (`RejoinOfferChanged`), and `confirm_rejoin`
  refuses it (`offer_withdrawn`); `current` again lists it again. Before
  consent the application calls `check_rejoin_offer`: the node asks the
  author and reports `OfferChecked` — `Current`, `Withdrawn`, or after 30 s
  without an answer `Unconfirmed`. Consent is not blocked then (a copy that
  really is dead must not wait for an author who is offline); the event's
  `copy_ahead` (the held copy is at a later epoch than the offer) is shown
  as a hint only — the invitee cannot tell a stale offer from a valid one by
  itself, the author's selection decides (row V7).

## 13. A halted copy and its recovery (added 2026-12-16; AC-T-17)

A member's engine enters `Unrecoverable` when material it needs inside the
rollback horizon is permanently gone — a retained anchor of the fork epoch,
a checkpoint of its own commit — so it cannot evaluate a fork (Marmot
`group-state.md`, "Unrecoverable cases"). It then stops applying group
changes and refuses to send (`GroupUnrecoverableRepairRequired`), also after
a restart (the halt is durable). Such a copy is not silently rolled back
and not silently replaced: it is repaired by a verified Welcome, as MDK's
runtime repairs it (`marmot-session` group recovery,
`invitation-recovery.md` "Automatic rejoin of an Unrecoverable copy"), with
the `RECOVERY` frame in place of MDK's account-inbox wrap (ADR-021 item 10).

**The halted member's node.**
- Shows `FORKED` (`group_status`) and emits `GroupForked` once per episode
  (again after a restart). `send_text`, `send_app_event`, `rename` and
  `remove` refuse with `group_forked` before the engine, and an invite ends
  in `OpFailed`; nothing is staged or sent.
- Asks one admin of its frozen copy at a time, in the order of their account
  keys (only admins that are peers): request `{g, r, x, k: 0, d}` — group,
  a fresh 32-byte request id, expiry (now + 10 min), and `d` = SHA-256 of
  its copy's MLS signature key. It sends again after 5, 15, 30, 60, 120,
  120 … s while no challenge came; at expiry it asks the next admin with a
  new request id.
- On a challenge `{…, k: 1, s}` from the admin it asked, for that request,
  naming its own key: makes a fresh KeyPackage and has its engine sign the
  grant (`sign_group_recovery` — refused for a usable copy), and sends
  `{…, k: 2, s, p, sig}`, again on the same schedule until the Welcome
  comes. A repeated challenge gets the same grant; a challenge from a newer
  epoch of the same admin replaces it; an older one is ignored.
- The Welcome of the recovery commit joins at once (the engine installs a
  Welcome for an `Unrecoverable` copy without consent; MDK's rule). The
  episode ends: `GroupRecovered {coordinator}`, and the KeyPackages made for
  its grants are deleted (the one the Welcome used is consumed already).
- 32 sends per episode, then `RecoveryParked` (also when no admin is a
  peer); `retry_recovery` starts a new episode.

**The admin's node (coordinator).**
- On a request: refuses an expiry in the past or more than 11 min ahead; asks
  its engine for the source (`group_recovery_source`: the copy healthy and
  settled, the coordinator an admin, a current leaf of the sender's account
  with that signing key, not the coordinator's own) and answers with the
  challenge; a repeated request gets the same challenge. At most one open
  recovery per leaf, 256 in all; none for a member of a group within 10 min
  of the last one staged for it.
- On a grant for its challenge: `validate_member_recovery` (membership,
  authority, the source still exact, the KeyPackage the member's and of its
  signing key, the device signature), then one `RecoverMembers` commit —
  frozen (H1), sent, confirmed on the first `DELIVERED`, its Welcome then
  released (as an invite's). `MemberRecovered {member}` to the application.
  An unsettled group is retried after 5 s; a moved source is challenged
  again.

**What is kept where.** Both roles keep their state in memory. After a
restart a halted copy starts a new request (and the application is told
`GroupForked` again); a coordinator forgets open challenges (the member asks
again) but a staged commit is a frozen fanout the engine resumes (H4), and
the engine refuses a second recovery of a leaf while one is in flight.

**Not covered.** A member whose own key is lost cannot sign a grant: it
needs a new invite (Phase 4 enrollment). An admin that is itself halted
cannot coordinate (the engine refuses); with every admin halted the group
needs a new group. History whose epoch secrets were pruned is not restored
(MDK says the same).

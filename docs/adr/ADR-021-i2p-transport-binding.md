# ADR-021: INIM I2P transport binding for Marmot

Status: draft (Phase 0) — the E-0 stand-in is implemented and tested
(2026-12-14); the wire binding is decided before Phase 3 code over real
frames, after ADR-002 (data plane) and E-10 (datagram size).

## Context
Marmot v2 separates the protocol from its transports: a transport binding
says how group messages and Welcomes travel, how they are identified and
de-duplicated, and what the host does around publication
(`marmot-protocol/marmot` `transports/README.md`, read at `487afcd1`). The
Nostr binding (relays, `0x8004` routing component, gift-wrapped Welcomes) is
never used by INIM (spec §1, ADR-020). INIM defines an I2P binding.

## What E-0 fixed (implemented in `crates/inim-mls`, tested)

- **Envelope**: the MLS message bytes are the payload, unchanged; the
  engine's `TransportEnvelope::GroupMessage{transport_group_id}` is the MLS
  group id (INIM never installs a routing component that would change it);
  `TransportEnvelope::Welcome{recipient}` carries the invitee's account id.
- **Ids**: a group message's transport id is
  `SHA-256("INIM/i2p/msg/v1" ‖ len ‖ ciphertext)` — content-derived, so a
  retry of the frozen bytes has the same id and receivers de-duplicate it
  (`Ignored{Duplicate}`, E0-4a); a Welcome delivery's id is
  `SHA-256("INIM/i2p/welcome/v1" ‖ local id ‖ recipient ‖ ciphertext)`.
- **Welcome confidentiality**: the Welcome ciphertext travels raw inside the
  end-to-end encrypted, destination-authenticated I2P session to the invitee
  (spec §6.5 step 5); no extra seal. (The engine's `InboxSealed` path stays
  available if a hub or relay ever stores Welcomes for others.)
- **Endpoints**: one fanout endpoint per recipient. E-0 uses the member id;
  Phase 3 maps it to the member's I2P Destination from `peer_auth`.
- **Host contract** H1–H5 (ADR-007): freeze before send, confirm on the first
  ACK, ACK after ingest, restart, scheduler duties.
- **No Nostr transport code**: no `transport-*`, relay, pool, SDK, session or
  app crate; no async runtime in the engine closure (E0-1b).

## Open (decide here before Phase 3 code)

1. Frame mapping (spec §6.3): one `EVENT` frame per MLS message; frame
   header fields (group id, transport id, kind), and whether the transport id
   is sent or recomputed by the receiver (recomputing proves the bytes).
2. Size: Welcome ≈ 1.2 KB + 0.34 KB per member, commit 9.3 KB at 100
   members, a 10-byte message 352 B [M: E-0]. One I2CP payload (62 686 B)
   holds a Welcome up to ≈ 180 members; the practical datagram size comes
   from E-10. Fragmentation and reassembly limits for Welcomes and large
   commits; Datagram2 vs Datagram3 per frame kind (ADR-002).
   E-10 (stand mode `e10`, [results](../plans/e10-results.md)): the frame
   size is the Datagram2 payload that fits n\* tunnel messages, n\* from
   `e10-decision.py`; local runs n\* = 7 → 6568 B (6753 B as Datagram3);
   the value of record comes from E-10's CI run of record. A datagram that
   fits I2CP but not the garlic message is dropped silently by the
   sender's router (`MessageStatus` 4), and a bundled LeaseSet adds about
   760 B to the first datagram after a LeaseSet change [M: E-10].
3. ACK semantics per level (§8): transport ACK (frame received and handed to
   `ingest`) is what H2 confirms on; which ACK carries `(epoch, truncated
   epoch_authenticator)`.
4. KeyPackage transport (spec §6.4/§6.5): inside `ENROLL_REQ` and over
   established sessions; never published.
5. Retry and give-up policy per recipient (members offline for days): the
   fanout stays non-terminal; when a member leaves the group its targets are
   abandoned (the fanout API has target abandonment).
6. Conformance: byte-level vectors against the engine's conformance vectors
   (Phase 3), and the binding checklist of `transports/README.md`.

## Verification
E0-1…E0-6 ([e0-test-matrix.md](../plans/e0-test-matrix.md)); Phase 3 fault
tests over real frames.

# The INIM I2P binding (Marmot transport document)

Answers the Marmot transport checklist (`marmot-protocol/marmot`
`transports/README.md` at `487afcd1`) for INIM's binding. Decisions: ADR-021,
[p3-binding.md](plans/p3-binding.md); code: `crates/inim-wire` (frames),
`crates/inim-node` (node), `crates/inim-mls` (engine side); verification:
[p3-results.md](plans/p3-results.md). It defines delivery only: no Marmot
account identity, app payload shape, credential binding, branch selection or
component bytes (those stay Marmot's).

| Checklist item | INIM I2P binding |
|---|---|
| Transport name and version | `inim-i2p`, wire version 1 (frame key `v`; another value is refused with `protocol_mismatch`, never downgraded) |
| Group delivery address | the MLS group id (`EVENT` body field `g`). INIM never installs the Nostr routing component, so the engine's transport group id is the MLS group id |
| Recipient inbox address | none: a Welcome goes directly to the invitee's I2P Destination, which the inviter holds as an authorized peer |
| Envelope for group messages | one INIM frame (deterministic CBOR, ADR-003): `{v: 1, t: 2 (EVENT), id, fr?, b}`, body `{k: 0, g: group id, m}` with `m` = the MLS message wrapped under its epoch: `nonce(12) ‖ ChaCha20-Poly1305(key, nonce, mls, "inim/i2p/group-wrap/v1")` with key = the epoch's `MLS-Exporter("marmot", "group-event", 32)` (the key the engine gives every peeler) and nonce = the first 12 bytes of `SHA-256("inim/i2p/group-wrap/nonce/v1" ‖ key ‖ mls)`, as Marmot's own transports wrap group messages, so a message of an epoch or branch the receiver has not adopted fails to peel and the engine keeps it for its candidate branches; transport id `SHA-256("INIM/i2p/msg/v1" ‖ u64be(len m) ‖ m)`, frame id = its first 16 bytes |
| Envelope for Welcomes | `EVENT` body `{k: 1, m: MLS Welcome bytes}`, raw inside the end-to-end encrypted, destination-authenticated I2P session (no inbox seal); transport id `SHA-256("INIM/i2p/welcome/v1" ‖ u64be(32) ‖ recipient account id ‖ u64be(len m) ‖ m)` |
| Publish targets and acknowledgement | one target per recipient: the commit's committed roster without the sender, or the invitee for a Welcome. The receiver answers `ACK` `RECEIVED` per fragment and of the whole message `DELIVERED` once it is stored (a commit, a Welcome: taken in), `RECEIVED` while it is held unopened, `UNREADABLE` when it will never be read as it was encrypted (ADR-021 item 11, 2026-12-24). A commit is confirmed to the engine on the **first `DELIVERED` or whole-message `RECEIVED`** (never on a fragment's `RECEIVED`, never on local queueing). What the receiver can do nothing with yet (a passing engine error, `ResourceRefused`, a group message for a group not joined yet) is answered `RECEIVED` with an empty fragment list: nothing is held, the sender retries (ADR-021 item 12); a `TransportDeferred` message is answered with `RECEIVED` (the engine retains it durably and processes it once it can open it; the receiver then says what became of it) |
| Redundant fanout, outstanding obligations | the engine's frozen `OutboundFanout` is the outbox (written before the first send). Every outstanding target is retried with identical bytes: first after 3 s, ×2, ±20 % deterministic jitter, cap 10 min; Datagram3 first, Datagram2 on the first retry, alternating; a cold peer gets one unit, then the next on its ACK or after 200 ms; window 8 units; since 2026-12-25 (ADR-021 item 13) the wait follows the round trip to that peer, 1 s to 60 s, the window goes from 12 to 64 units, and a unit that later ones have overtaken goes again at once; a peer that left 4 attempts unanswered is asked with one unit of the oldest frame and one of another in turn, 1 min apart at most in the first hour (ADR-021 item 13), then 10 min, after a day 1 h, and when it is heard again every waiting frame is resent at once in send order (ADR-021 item 12); no message leaves more than 64 places ahead of the oldest one of its group the peer has not taken; a message the peer could not read is encrypted again, at most 5 times (ADR-021 item 11). After the first ACK a message's other targets are retried for 14 days, then abandoned, as are those of members who left; a commit's stay owed to whoever is still a member. A restart resends every outstanding target |
| Receive filters / fetch rules | frames are accepted only from authorized peers' Destinations (dropped before parsing otherwise). Since 2026-12-25 a member of a group of three or more fetches what it lacks from any other: `SYNC_REQ`/`SYNC_RESP` compare what both have, and what is asked for comes as the `EVENT` it was, so that all of the above holds for it (ADR-021 item 14) |
| Duplicate ids and replay | the receiver recomputes the transport id from the bytes (never trusts the wire); the engine de-duplicates by id; a recently completed frame is re-acknowledged without reprocessing; the application stores a payload once per MLS message id and per app event id |
| Stale-input hints | none in the envelope |
| Validation before peeling | frame size ≤ 6 571 B per datagram; canonical CBOR, known keys only, known type; fragments `count` 2…64, `index < count`; reassembly ≤ 8 frames per peer, 4 MiB, 120 s; a reassembled body whose recomputed id does not match its frame id is dropped without ACK |
| Required components / capabilities | INIM KeyPackages advertise `0x8001`, `0x8003`, `0x800c` and the leaf-only `0x8009`; never `0x8004`. A group, Welcome or KeyPackage requiring the Nostr routing component is refused (`relay_list_not_inim`) |
| Privacy of exposed metadata | inside I2P, only authorized peers see frames; a frame carries no sender, conversation name, content or file name; the group id is the only conversation-linked datum and is visible only to the members' Destinations. The `ACK` diagnostic carries an epoch and 8 bytes of a digest of an exporter secret, which reveal nothing about the key. Router metadata (timing, sizes) is I2P's; frames are fragmented to one size class (≤ 6 571 B) |

KeyPackages (not a checklist item, transport-specific delivery): `KP_FETCH`
(empty body) / `KP_RESP` `{q, k}` or `{q, e}` over the authorized session, a
fresh KeyPackage per peer, idempotent by request id, at most two unused
per peer, given out in turn and never again once a Welcome came for them,
never published; the requester checks identity, profile,
capabilities, lifetime and the absence of `0x8004`.

Interop: content-compatible with Marmot, not wire-compatible with the Nostr
binding (spec §6.1). Vectors: `crates/inim-wire/vectors/wire.v1.json`.

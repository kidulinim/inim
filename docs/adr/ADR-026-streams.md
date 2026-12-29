# ADR-026: Stream plane — QUIC over Datagram3 on the lanes

**Status: accepted (2026-12-28)** with spec v0.13 §7.11; the numbers of its
settings are decided by E-13 ([matrix](../plans/e13-test-matrix.md),
[plan and first results](../plans/e13-plan.md)). Written by an independent expert as a draft (2026-12-22), checked and amended by L1.

- **Spec:** v0.13 §7.4, §7.6, §7.9, §7.10, §7.11, §14.2.
- **Builds on:** ADR-002 (datagram-first), ADR-005 (`HELLO`, reset), ADR-023
  (lanes), ADR-025 (actions and events), E-3, E-5, E-7, E-10.
- **Evidence so far:** a research prototype on a local stand, marked [P] in the
  spec, run by its author over the router of 2026-12-22 and by L1 over that of
  2026-12-28. It explains the choices; it proves no criterion.

## Question

Files and contact services need ordered streams with flow and congestion
control. The frame layer has a fixed window of 8 frames and no congestion
control. What carries streams, on which Destination, and with which keys?

## Decision

1. **QUIC v1** without a socket (`quinn-proto`), one endpoint per contact, its
   packets as Datagram3 payload on I2CP port 1.
2. **On the contact's lane.** No Destination, LeaseSet, tunnel or credential is
   added; F-4, F-9, revocation and re-resolution apply unchanged.
3. **Raw Ed25519 keys per contact** (RFC 7250), sent inside MLS as
   `inim.stream.key.v1`, which also says which of the other's keys the sender holds, so
   that copies restored from an old state find together. When which key is said was worked
   out on a model that visits every state ([e13-node.md](../plans/e13-node.md), amended
   2026-12-29: each side says its key by itself to a contact that is there; the same number with
   another key counts; a limit of an hour for a key said again and one for a new one); `X25519MLKEM768` only; no tickets, 0-RTT, server name,
   migration, keepalive.
4. **Two ceilings on the bytes in flight**, per contact (256 KiB) and per lane
   (384 KiB), inside the congestion controller. Frames leave first.
5. **Only to a warm contact**, at most one own connection per contact. One without an
   open stream ends silently after 180 s; an open stream may be silent for as long as
   it likes. QUIC's idle limit is off, since it does not ask for open streams: with
   180 s an ssh session without input broke off after 200 s of silence, without it
   the same went on after 8 hours, and no packet was sent meanwhile (tried on a model
   with `quinn-proto` 0.11.19 by the draft's author). In its place: the end when bytes
   of a stream or a `PING` that asks are not acknowledged for 180 s, or the contact has
   not been heard for 24 h.
   **Who only waits asks with a `PING`**: after the contact's `HELLO`, and after 60 s
   without a word when announced bytes are due. The answer of a node that does not know
   the connection is QUIC's stateless reset, so the key of the resets is derived from the
   side's stream key for the contact and outlives a restart (`EndpointConfig::reset_key`;
   by default the library makes a new one at every start, and then nothing is answered).
   The connection ids stay random (`RandomConnectionIdGenerator`): the library's other
   generator would need a second lasting key and signs with a hash that is no
   cryptographic one. An endpoint with random ids answers every unknown packet, which
   is right here: only the contact can send one.
   **Nobody is told of every outage.** Therefore a `PING` every 10 s while something
   that counts for the 180 s is unacknowledged and nothing comes. And a guest who waits
   for a program's answer has no reason to ask, so the side that has ended a connection
   for want of an acknowledgement keeps its last datagram, the `CONNECTION_CLOSE`, and
   sends it again, for a day at most. The guest's connection is alive and takes it; a
   second copy is a packet number seen before and is dropped. No frame and no key of our
   own is needed. A packet of the guest that was on its way at that moment carries the
   connection id he uses, so he still has the connection and is told again (2026-12-29).
   What a guest sends that knows the connection no more is a reset, and it
   ends the sending: as a word of the contact it would keep the two going for a day (on a
   model 7100 datagrams in the first hour). (All from the draft's author.)
   `EndpointConfig::min_reset_interval` is 5 s instead of 20 ms, since with random ids a
   reset is itself a packet of an unknown connection and is answered.
6. **The library is watched.** `quinn-proto` had 21 published faults by
   2026-12-28, two of them in September with which a peer ends the process
   (mended in 0.11.18). Therefore: at least 0.11.19; streams read in order only
   (CVE-2026-142232 is open up to 0.11.19 and concerns reading out of order);
   the plane of each contact is a task of its own whose panic ends that
   contact's connections and nothing else (`panic = "unwind"` stays in the release
   profile); a CI step checks the lock file against RustSec. Whoever reaches the
   library at all is a contact with a stream key: the router and the port rule
   (§7.6) stand before it.
7. **A connection belongs to a contact, not to a path.** Another tunnel (fork
   patch `0037`), another network (`0035`) and a session begun anew change
   nothing for it; after `network.changed` the transport calls
   `Connection::path_changed`, and round trip and bandwidth are measured anew. A
   connection with an open stream sends a `PING` then, and so does a side that hears
   from the contact again after 10 s with something unacknowledged. These go above the
   window (the controller of decision 4 lets one packet more through), since
   `Connection::ping` waits for the window like data. So does the
   `CONNECTION_CLOSE` in 0.11.19: with a full window nobody empties any more it would
   never go out (quinn issue #2785, mended upstream after that version only).
   After an outage the first acknowledgement may be for a packet from before it, and
   the library takes the outage for a round trip; the plane calls `path_changed` then
   as well, so that only packets sent since are measured.
8. **The congestion control is INIM's own** (`Rounds`, `crates/inim-stream`), some 200
   lines behind the library's interface. A path through tunnels loses packets without
   being full, has one slow place with seconds of room before it, and is another path
   every ten minutes. Cubic takes every loss for a full path. The library's BBR looks at
   arrivals, as one should here, but in 0.11.19 (and upstream in December 2026) its
   bandwidth is a maximum that only a larger one replaces, and its round trip the
   shortest of the connection's life (quinn issue #3017): after its start it is a window
   as large as the ceiling. `Rounds` does what BBR means to: the best speed of the last 8
   round trips times the round trip of the empty way, 1.6 times that much on the way, and
   every eighth round 0.75 times, so that what waits runs off and the way without it is
   seen. The round trip is taken from these rounds alone: the mean of the last three
   without the longest, at most 1.5 times the shortest of the last 16. The shortest itself
   would not do where the way wanders by itself: one lucky round made the window too
   small for as long as it was remembered. No loss makes it slower. Table in [e13-plan.md](../plans/e13-plan.md) §5. BBR
   and Cubic stay selectable until E-13 has compared the three on the network.

## Stream header and status

As in the spec: `u16` length, then a CBOR map. Vectors for every type and status,
for the entries of a folder and for `inim.stream.key.v1`:
`crates/inim-wire/vectors/stream.v1.json`, checked by an independent decoder
(`crates/ci/stream-vectors.py`).

| Status | Meaning | Sent to |
|---|---|---|
| 0 | ok | |
| 1 | refused: no right, unknown, removed, switched off, unknown type | anyone; 200 ms after the request |
| 2 | waiting for the host's decision | a guest whose rule is `ask` |
| 3 | gone: offer withdrawn, expired or source changed | the offer's own conversation |
| 4 | busy: a limit is reached | a guest with a right |
| 5 | unavailable: the local program does not answer | a guest with a right |
| 6 | version | |

QUIC application error codes: 0 closed · 1 protocol · 2 internal · 3 limit ·
4 rule changed · 5 profile locked. Never a text.

## Alternatives

| Alternative | Why not |
|---|---|
| A Destination of its own for streams | One more LeaseSet that follows a person's transfers; its own keys, rotation, revocation, restart handling and lanes. Measured gain: messages beside a download wait 0.05 s less on the usual path, 0.6 s less on a bad one [P] |
| A larger window for frames | Congestion control, several streams and flow control would have to be written: a QUIC of our own |
| I2P's streaming protocol in the core | Rejected in ADR-002; slower than datagrams in E-3; ours to maintain |
| Keys from an MLS exporter | Both sides must be in the same epoch; a forked or recovering copy would lose its streams |
| BBR as the library has it, behind the ceilings | As fast, and the messages behind it wait 7 s instead of 2 s on a slow path (model) |
| A fork of the library | Two faults of 0.11.19 concern us, and both can be avoided from outside. `noq`, iroh's fork, is made for several paths and holes in NATs, which streams over I2P have no use for |
| `ring` instead of `aws-lc-rs` | No post-quantum key exchange; rustls recommends `aws-lc-rs` |

## Consequences

- New crates `inim-stream` (QUIC, no I/O) and `inim-services` (§6.9, §6.12);
  `inim-transport` splits inbound units by port and gets a second queue; actions
  A10, A11 and event E12 (ADR-025); one migration. `inim-services` asks a table of rights
  that the node keeps ready (ADR-010), not the node.
- For the API a stream is reading and writing with an end of its own in each
  direction. An IPC connection that has been given one carries its bytes from the answer
  on, one stream each, and no JSON (as `STREAM ACCEPT` does in I2P's SAM v3).
- `crypto.ratchet.inboundTags=1024` on lanes costs memory in the router.
- Fork patches `0038`–`0040` are a precondition: a stream sends most at its start,
  when the session is answered with New Session Replies.
- What fork patch `0037` does after 0.95 s without an answer was made for messages,
  which wait for an answer each. For streams the lane tells the router nothing new;
  whether its rule disturbs a transfer is row S15.

## Open, for E-13

A router-wide ceiling for several lanes; a hidden router with its six neighbours
(F-14); SSU2 (its queue works by age, not by
count); the three ways of congestion control on the real network; memory and battery on
a phone. (`aws-lc-rs` on Android arm64 and Windows: built and tested with E13.1.)

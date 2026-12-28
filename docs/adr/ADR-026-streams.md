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
   that copies restored from an old state find together; `X25519MLKEM768` only; no tickets, 0-RTT, server name,
   migration, keepalive.
4. **Two ceilings on the bytes in flight**, per contact (256 KiB) and per lane
   (384 KiB), inside the congestion controller. Frames leave first.
5. **Only to a warm contact**, at most one own connection per contact. One without an
   open stream ends silently after 180 s; an open stream may be silent for as long as
   it likes. QUIC's idle limit is off, since it does not ask for open streams: with
   180 s an ssh session without input broke off after 200 s of silence, without it
   the same went on after 8 hours, and no packet was sent meanwhile (tried on a model
   with `quinn-proto` 0.11.19 by the draft's author). In its place: the end when
   something sent is not acknowledged for 180 s or the contact has not been heard for
   24 h, and one `PING` after its `HELLO` when streams are open.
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
   `Connection::path_changed`, and round trip and bandwidth are measured anew.

## Stream header and status

As in the spec: `u16` length, then a CBOR map. Vectors for every type and status
go into `crates/inim-wire` before the code that uses them.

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
count); BBR against Cubic on the real network; `aws-lc-rs` on Android and
Windows; memory and battery on a phone.

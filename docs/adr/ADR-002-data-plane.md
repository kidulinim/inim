# ADR-002: Data plane — datagram vs streaming

Status: draft (Phase 0) — decided by experiment E-3 (Phase 1)

## Context
I2CP is a message interface; TCP-style streaming is a library a non-Java client must implement itself [V]. i2pd's streaming code is internal to the router (spec §7.4).

## Options
- A. Datagram-first (proposed default): one datagram out, one ACK back. Needs frame reliability (required anyway, §8). Datagram2 (proto 19) gives authenticated + replay prevention [V]; Datagram3 (20) is repliable/unauthenticated. i2pd support for 19/20 is [TV] (fork requirement F-9).
- B. Streaming over I2CP: implement the streaming protocol in Rust. Fallback only.
- C. Fork-provided stream endpoint: lock-in risk; rejected unless E-3 forces it.

## Decision criteria (E-3)
Cold/warm first-message latency, p50/p95 delivery, loss, throughput, MTU (E-10: is >= 8 KB reliable?), behavior with revoked credentials.

## Invariants
- The sender of every inbound unit is an authenticated Destination mapped to an authorized contact (§7.6). Datagram3 alone is insufficient for control frames.
- The I2pTransport contract (§7.10) stays valid for either choice.

## Input from F-9 (fork patch 0012, [f9-datagrams.md](../plans/f9-datagrams.md))
Facts for E-3, not a decision:
- Protocols 19/20 pass through I2CP on the pinned base; the core builds the datagrams. The [TV] on "i2pd support for 19/20" is closed for the I2CP path.
- With the session option `inim.requireDatagramSender`, a Datagram2/3 reaches the core only with a router-proven sender (bound to the delivering ratchet session's static key through the sender's LeaseSet, or a Datagram2 signature over the target's hash). With F-4 this gives Datagram3 an authenticated sender; whether that is enough for control frames is for this ADR to decide.
- Datagram2 "replay prevention" is only against replay to another Destination (the signed prelude is the target's hash); 2.61.0's own `DatagramDestination` even signs the sender's hash (fixed upstream in 3.0.0).
- A Datagram3 needs the receiver to hold the sender's LeaseSet (bundled copy or b33 resolve); otherwise it is dropped.
- Largest I2CP payload on the fork: 62 686 bytes (E-10 starts from here).
- Cold start: before the receiver's reply every message is a New Session, and a destination accepts at most one New Session per 200 ms (upstream); a burst of first messages loses all but one. E-3 should measure first-message loss and latency.

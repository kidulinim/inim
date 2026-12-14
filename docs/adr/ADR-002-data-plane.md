# ADR-002: Data plane — datagram vs streaming

Status: **A (datagram-first) proposed by E-3** — decided with E-3's CI run of record ([results](../plans/e3-results.md), decision rule in [e3-test-matrix.md](../plans/e3-test-matrix.md)). Draft since Phase 0.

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

## Decision (E-3, stand mode `e3`)

Proposed on 2026-12-14 from three local runs that meet the decision rule D1–D3;
it takes effect with E-3's CI run of record ([e3-results.md](../plans/e3-results.md)).

1. **A: datagram-first** for every unit: messages, control frames, file
   chunks and, later, calls. B (streaming in the core) is not implemented; C
   stays rejected. Reasons from E-3: on the same tunnels and sessions a
   datagram and its `ACK` answered faster than a stream message (warm p95
   3–5 ms against 10–122 ms on the stand; a new stream's first answer took
   about 310 ms, up to 1.3 s, against 4–46 ms for a first datagram, because
   i2pd's sender paces a new stream); a window of 8 × 4 KiB Datagram3 chunks moved 1 MiB as
   fast as i2pd's streaming sender; revocation stops both alike. Streaming
   would add the protocol to the core and remove none of the frame layer:
   the core needs frame ids, `ACK` levels and deduplication anyway (§8).
2. **Datagram3 with the router's sender check.** Every INIM I2CP session sets
   `inim.requireDatagramSender=true` (F-9); the core never turns it off. A
   Datagram3 then reaches the core only `bound`: the sender's LeaseSet lists
   the static key of the ratchet session that delivered it. In E-3 all 485
   checked datagrams were `bound`, the first unit of every fresh sender
   included (the receiver holds the sender's LeaseSet from the copy bundled
   in its first message). A Datagram3 is about 156 bytes smaller than a
   Datagram2 for a 256-byte unit (313 against 469–471 I2CP bytes) and needs
   no signature. The invariant "Datagram3 alone is insufficient for control
   frames" is met by the check: a control frame is accepted only as a
   checked datagram, never from a session without the check.
3. **Datagram2 for the retry.** A frame not acknowledged in time is retried
   once as a Datagram2: its signature proves the sender without the
   LeaseSet binding, so it also passes when the receiver's copy of the
   sender's LeaseSet has expired (E-4: the copy lives until that LeaseSet's
   own expiry). Further retries alternate as the frame layer decides.
4. **Requirements for the frame layer (Phase 5)**, measured:
   - to a peer without an established session, send one unit and wait for
     its `ACK` (or at least 200 ms) before the next: a burst of 10 first
     units delivered 1–3 (the receiver's New Session limit dropped the
     rest); one retry round after 3 s delivered them;
   - every unit has a retry timer: `MessageStatus` 4 means "sent", not
     "delivered" (after revocation the sender still got 4);
   - a window of 8 unacknowledged 4 KiB chunks is enough to match streaming
     on the stand; rate control on the real network is Phase 5 work, with
     E-10 for chunk sizes above 4 KiB;
   - revocation is silent on both paths: the sender learns it only from
     missing `ACK`s.
5. The `I2pTransport` contract (§7.10) is unchanged. Spec §7.4 still says
   "Proposed"; it is updated with the Phase 1 gate review.

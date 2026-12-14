# E-3 — datagrams against streaming (ADR-002)

**Status:** implemented (stand mode `e3`). Criteria:
[`e3-test-matrix.md`](e3-test-matrix.md). Results: [`e3-results.md`](e3-results.md).
Decision record: [ADR-002](../adr/ADR-002-data-plane.md).

**Sources:**
- spec v0.11 §7.4 / ADR-002: option A (datagram-first), B (streaming over
  I2CP, implemented in the core), C (a stream endpoint in the fork, rejected
  unless E-3 forces it); "Final decision by experiment E-3 (first-message
  latency cold/warm, p50/p95 delivery time, loss, throughput, behavior with
  revoked credentials)";
- §8: frames, `ACK`, retry and deduplication are required whatever the
  transport;
- Appendix C E-3: "Datagram2/3 vs streaming: latency (cold/warm), delivery
  rate, throughput, MTU". MTU is E-10's question; E-3 uses 256-byte units
  and 4 KiB chunks only;
- F-9 ([f9-datagrams.md](f9-datagrams.md)): Datagram2/3 over I2CP, the
  router's sender check (`inim.requireDatagramSender`), the New Session limit
  of one per 200 ms.

## 1. What differs between A and B

Both options travel the same way below I2CP: every unit is the payload of an
I2NP Data message, end-to-end encrypted in the same ECIES-X25519 ratchet
session, through the same tunnels. I2CP has no protocols: the client builds
the datagram or the streaming packet and the router carries it. So E-3 does
not compare two networks. It compares what rides on top:

| | A. Datagram + frame layer (core) | B. Streaming (core) |
|---|---|---|
| Per unit | one datagram; the receiver's frame layer answers with an `ACK` | a stream packet; SYN round trip before the first answer |
| Header | Datagram2: sender Destination + signature; Datagram3: sender hash | 22 bytes, SYN with sender Destination + signature |
| Sender proof | F-9 check (signature or LeaseSet binding) | SYN signature; later packets bound by the stream |
| Loss | the frame layer retries (needed anyway, §8) | the protocol retransmits |
| Order, flow | frames carry ids; the core orders | built in (window, pacing) |
| Work in the core | frames, `ACK`, retry, rate (§8, Phase 5) | all of the above plus the streaming protocol |

## 2. How E-3 measures

**One process, one clock.** The probe (`e1-probe.py e3`) runs every client
session of both routers and the application behind the stream, so a one-way
time is the receive time minus the send time on the same clock.

**A, as the core would do it.** The probe builds Datagram2 and Datagram3
(F-9's encoders). S, an I2CP owner session on srv with the F-9 check on,
answers every datagram with a small Datagram3 of its own: the frame layer's
`ACK` in its simplest form.

**B at its best.** The client end of each stream is the probe, built as the
core would have to build it over I2CP: SYN (signed by `e1-keyhelper
build-syn`), data packets, plain ACKs, in-order reassembly, retransmission
after a timeout. The server end is i2pd's own streaming: srv's server tunnel
E in front of a TCP application inside the probe (echo, or a bulk download).
Bulk data is sent by i2pd's implementation (window, pacing), so the
throughput of B is that of a mature sender.

**Same conditions.** Every receiver is on srv, every sender on cli; every
LeaseSet is an Encrypted LeaseSet2 with per-client DH authorization; the
senders hold their credentials in cli's key ring (F-1 over the control
channel, F-8).

**Stand, not the I2P network.** The stand is four routers on loopback:
hop latency is microseconds, so absolute times are milliseconds where the
real network takes hundreds of milliseconds to seconds. E-3 records
relative costs (round trips, retransmissions, overhead) and behaviour (New
Session limit, revocation), which carry over; it does not predict real
latencies.

### Roles

| Role | Keys | Where | What |
|---|---|---|---|
| S | `e3-s.keys` | srv, I2CP owner session | receives datagrams (`inim.requireDatagramSender=true`), answers each with a Datagram3 |
| E | `srv.keys` | srv, `tunnels.conf` server tunnel | i2pd's streaming → `127.0.0.1:20191` (the probe's TCP application) |
| C | `cli.keys` | cli, I2CP owner session | the established sender: warm units, throughput, revocation |
| k21–k23, k31–k33, ks1–ks3 | `e3-<tag>.keys` | cli | fresh senders: the first unit of each (Datagram2, Datagram3, streaming) |
| b2, b3, bs | `e3-<tag>.keys` | cli | fresh senders: a burst of 10 at once |

S's LeaseSet lists one credential, held by every datagram sender; E's lists
`SRV_AUTH_PUB` (as in E-1), held by every streaming sender. Sharing a
credential is wrong for INIM (§7.2) and irrelevant for the measurement. All
14 owner sessions and both receivers are set up before the first
measurement; a fresh sender is cold because it has no ratchet session yet,
not because its LeaseSet is new.

### Measurements (stand rows, [matrix](e3-test-matrix.md))

| Row | What | How |
|---|---|---|
| 1 warm | delivery, loss, p50/p95 one-way time and round trip on established sessions | C: 100 Datagram2, 100 Datagram3 (each answered by S), 100 stream messages (echoed by the application), one at a time, 256 bytes each |
| 2 cold | the first unit of a sender without a ratchet session | 3 fresh senders per path; for streaming the SYN carries the message |
| 3 burst | 10 units at once from a fresh sender: the New Session limit | first pass after 3 s, then one retry round of what is missing (the frame layer's retry); for streaming the client retransmits |
| 4 throughput | 1 MiB | A: Datagram3 chunks of 4 KiB, 8 unacknowledged at most, retry after 3 s; B: the application sends 1 MiB down a stream, i2pd sends, the probe acknowledges |
| 5 revocation | what passes after the receiver revokes the sender | F-4 allowlist on S and on E (srv's control channel) with C's key, one unit each way, then `allowlist.remove`; afterwards a Datagram3, a message on the open stream and a new SYN |
| 6 router | the sender proof on S | srv's log: one F-9 line per checked datagram, all `bound` |
| 7 overhead | bytes on I2CP for a 256-byte unit | the probe's own I2CP payload lengths (gzip included) |

## 3. Decision rule

Fixed before the first CI run ([matrix](e3-test-matrix.md), §Decision) and
applied to the run of record in [results](e3-results.md).

## 4. Not covered here

- Latency on the real I2P network (seconds, lossy hops): the relative costs
  measured here (round trips, retransmissions) multiply there.
- Units above 4 KiB: E-10.
- A Datagram3 after the receiver's copy of the sender's LeaseSet expired
  (E-4: the copy lives until that LeaseSet's expiry). In this run every
  receiver had the sender's LeaseSet from the bundled copy; the frame layer's
  retry as Datagram2 covers the other case (ADR-002).
- Java I2P routers on the path: E-9.
- Battery and radio cost of either option: E-8.

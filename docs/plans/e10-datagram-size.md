# E-10 — datagram size and the frame size (MTU)

**Status:** implemented (stand mode `e10`). Criteria and decision rule:
[`e10-test-matrix.md`](e10-test-matrix.md). Results:
[`e10-results.md`](e10-results.md). Owner decision 2026-12-14: E-10 belongs
to the Phase 1 exit gate (AC-P1-G03).

**Sources:**
- spec v0.12 Appendix C E-10: "Does a Datagram path accept ≥ 8 KB reliably;
  fragmentation thresholds" — pass criterion "MTU fixed"; §6.3 (frames larger
  than the MTU are fragmented); ADR-021 open item 2 (frame size, fragmentation
  of Welcomes and large commits); ADR-002 (Datagram3 frames, Datagram2 for
  the retry);
- I2P documentation [V]: every I2NP message is cut into 1 KB tunnel messages
  (956 bytes in the first fragment, 996 in each follow-on); the drop
  probability of a message grows exponentially with the number of tunnel
  messages; the recommended datagram size is a few KB, at most about 10 KB;
  a payload should fill whole tunnel messages;
- i2pd 2.61.0 [code]: a garlic payload above `I2NP_MAX_MESSAGE_SIZE`
  (62 708) is refused ("Garlic: Payload length … is too long"); the ECIES
  payload adds a padding block of 4–19 bytes at random, and now and then an
  ACK request, ACKs, ratchet keys or the session's own LeaseSet;
- F-9: the largest I2CP `SendMessage` payload is 62 686 bytes.

## 1. What E-10 must deliver

ADR-021 needs one number: the size of an INIM frame on the wire — the
datagram payload that the frame layer fills before it fragments. Everything
larger (a commit of 9.3 KB at 100 members, a Welcome of 1.2 KB + 0.34 KB per
member, files) is cut into frames of that size and reassembled. E-10 fixes
that size from measurements on the stand and a stated loss model, and records
the hard limit above which a datagram never arrives.

## 2. What the stand can and cannot show

The stand's links are loopback: no tunnel message is lost on the way. So the
stand cannot measure how delivery falls with size on the I2P network. It can
measure everything that sets the size:

- the **exact overhead** a Datagram3 and a Datagram2 add between the
  payload and the garlic message that crosses the tunnels, read at the
  receiver's tunnel endpoint (srv's log, test-hook build);
- from it, the **largest payload that fits n tunnel messages**, n = 1…10,
  checked by sending it and reading its length at the endpoint;
- delivery and time at 14 sizes up to 60 KiB, Datagram2 and Datagram3;
- **throughput by size** with the same amount in flight;
- the **limit**: which payload passes, which the sender's router refuses, what
  the sender is told, and how much a bundled LeaseSet adds.

The loss on the real network enters only through the model in §3, with the
loss rates written down before the first CI run.

## 3. The decision rule

A frame of n tunnel messages and its `ACK` (one tunnel message, a Datagram3
of a few hundred bytes) each cross h = 6 hops (3-hop tunnels on both sides,
spec §7). If every tunnel message is lost at a hop with probability p, a
frame arrives with probability q^n and its `ACK` with q, q = (1 − p)^h. The
payload delivered per tunnel message sent is

    E_p(n) = S(n) / (1028 · (n + 1) / (q^n · q))

with S(n) the payload that fits n tunnel messages as a Datagram2 (a frame must
fit the same n as Datagram3 and as its Datagram2 retry, ADR-002). Small
frames waste the header and the `ACK`; large frames are lost more often.

**Rule:** n* is the largest n in 1…10 with E_p(n) ≥ 95 % of the best E_p for
both p = 0.2 % and p = 1 % per tunnel message per hop. The frame size is
S(n*), measured in row 2. The range 0.2–1 % is an assumption; when the real
network's loss is measured (E-9, Phase 4), the same rule gives the new size.

`i2pd-fork/scripts/e10-decision.py <e10.txt>` applies it.

## 4. Roles and rows

| Role | Keys | Where | What |
|---|---|---|---|
| S | `e10-s.keys` | srv, I2CP owner session, F-9 check on | answers every datagram with a small Datagram3 |
| C | `cli.keys` | cli, I2CP owner session | sends |

Tunnels as in every stand mode: length 1, 2 per direction.

| Row | What |
|---|---|
| 1 sweep | Datagram3 at 14 sizes 256 B…60 KiB (10 each), Datagram2 at 6 sizes 1 KiB…61 000 B (5 each): delivery, one-way time and round trip, I2CP bytes, garlic length at srv (median), tunnel messages |
| 2 aligned | for n = 1…10, the largest Datagram3 and Datagram2 payload that fits n tunnel messages (median overhead from row 1 minus a 16-byte margin for the random padding), 3 each: delivered, measured n |
| 3 throughput | 1 MiB of Datagram3 with 64 KiB in flight at 7 sizes (2, 4 and 7 tunnel messages, 8, 16, 32, 60 KiB): KiB/s, retransmissions, New Session drops at S |
| 4 limit | 62 300 B five times; 62 608 B three times (fits I2CP, too long for the garlic message: dropped by C's router); 62 700 B three times (over I2CP's limit: refused with `MessageStatus` 5); the size of the LeaseSet a session bundles after a change; 62 300 B right after a LeaseSet change; a burst after the refusals |
| 5 router | srv's log: every checked datagram `bound` |
| 6 overhead | garlic bytes over the payload, Datagram3 and Datagram2 |

## 5. Not covered

- Loss on the I2P network by size: the model in §3, until measured.
- Java I2P routers on the path (E-9): their tunnel and garlic code may add a
  different overhead; S(n) keeps a 16-byte margin only for i2pd's padding.
- Tunnels longer than one hop on the stand: the tunnel message size does not
  depend on the length; only the loss model does.

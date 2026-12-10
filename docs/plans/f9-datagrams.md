# F-9 — Datagram2 and Datagram3 over I2CP

**Status:** implemented (fork patch `0012`). Criteria:
[`f9-test-matrix.md`](f9-test-matrix.md). Results: [`f9-results.md`](f9-results.md).

**Sources:**
- spec v0.11 App. A F-9: "Datagram2 (protocol 19) and Datagram3 (20) over
  I2CP, if not present **[TV]**";
- §7.4 / ADR-002: "the sender of every inbound unit must be an authenticated
  Destination that maps to an authorized contact (§7.6). Datagram3 alone is
  not sufficient for control frames";
- §7.6 (allowlist by ECIES static key, `ecies_static_pub[]`), F-4;
- the datagram specification (Datagram2/3, Proposal 163): Datagram2 signs
  "the 32-byte hash of the target destination" as a prelude; Datagram3 is
  not authenticated.

## 1. What the pinned base does

### 1.1 I2CP passes datagrams through

I2CP has no protocol handling, by design. The client builds the datagram and
the gzip header: source and destination ports in MTIME (bytes 4–7), the
protocol in OS (byte 9). `SendMessage` puts that payload into an I2NP Data
message; on the receiving router `I2CPDestination::HandleDataMessage` hands
the payload of an inbound Data message to the client in `MessagePayload`,
byte for byte. Java's client library works the same way.

So the [TV] of F-9 closes as **present**: an I2CP client can send and receive
protocols 19 and 20 on 2.61.0 without a router change (phase-0 note:
[i2pd-2.61.0-phase0.md](../verification/i2pd-2.61.0-phase0.md)).

### 1.2 What I2CP loses: the session the message came through

i2pd's own `DatagramDestination` (SAM, UDP tunnels) receives each datagram
together with the ECIES-X25519 ratchet session it arrived on (`from`):

- Datagram2: if the cached LeaseSet of the `from` Destination lists the
  session's static key, the datagram is **bound** and the signature is not
  checked; a different key drops it; without a LeaseSet the signature is
  verified.
- Datagram3: bound as above, or dropped (no LeaseSet, no ratchet session).

`I2CPDestination::HandleDataMessage` ignores `from`, and `MessagePayload` has
no field for it. For an I2CP client a Datagram3 `fromhash` is a claim nobody
checked. With F-4 any allowlisted contact B can send a Datagram3 with contact
A's hash, and the core would attribute it to A. A Datagram2 is safe only if
the client verifies every signature itself.

This is the gap F-9 closes in the fork.

### 1.3 Upstream issues on the same path

| # | Issue (2.61.0) | Upstream | Here |
|---|---|---|---|
| U1 | `DatagramDestination` signs and verifies Datagram2 over the **sender's** hash; the specification signs the **target's** hash (a Datagram2 cannot be replayed to another Destination). 2.61.0 is therefore not interoperable on the signature path and has no cross-Destination replay protection | fixed in 3.0.0 (`3d14e955`, `f58f9e28`, `88000140`) | not on the INIM path (I2CP does not use `DatagramDestination`); the F-9 check uses the target's hash; not backported (F-7 strips the stock datagram users) |
| U2 | `I2CPDestination::SendMsgTo` and `SendMsg` copy the `SendMessage` payload into a 62 708-byte I2NP pool buffer without a size check, while I2CP allows 65 535 bytes. A payload over 62 718 bytes writes past the buffer (AddressSanitizer: heap-buffer-overflow, WRITE of size 65000, `SendMsgTo`) | fixed in master only (`de22c170`, 2026-11-13; in no release) | **backported**: E-10 sends exactly these sizes |
| U3 | `I2CPDestination::HandleDataMessage` computes `len - 4` without checking `len ≥ 4` | fixed in master | backported (one line) |
| U4 | `GzipInflator`'s stored-block shortcut reads byte 10 as a deflate header whatever FLG says, and ignores bytes after the first member | unchanged | F-9 does not use it (§2.3) |

## 2. Change (patch `0012`)

### 2.1 Option

I2CP session option `inim.requireDatagramSender` (default `false`: upstream
behaviour, every Data message goes to the client unchecked). The router logs
`I2CP: F-9: datagram sender check on for <b32>` once when a session sets it.

### 2.2 Check

With the option on, `HandleDataMessage` reads the protocol byte of the payload.
Protocols other than 19 and 20 pass as before. For 19 and 20 the router
decides before anything reaches the client:

| Outcome | Datagram | Condition | Delivered |
|---|---|---|---|
| `bound` | 19, 20 | the router holds a non-expired LeaseSet **of the claimed identity** (`from` / `fromhash`) and its X25519 key equals the static key of the ratchet session that delivered the message | yes |
| `signed` | 19 | no LeaseSet of `from`, or no ratchet session: the signature (or the offline signature and then the transient one) verifies over **this Destination's hash** ‖ flags ‖ options ‖ offline signature ‖ payload | yes |
| `key_mismatch` | 19, 20 | the LeaseSet exists and lists another key, or no X25519 key | no |
| `no_leaseset` | 20 | no valid LeaseSet of `fromhash` | no |
| `no_session` | 20 | not delivered by a ratchet session | no |
| `bad_signature` | 19 | signature or offline signature fails, or the offline signature expired | no |
| `malformed` | 19, 20 | gzip framing (§2.3), version nibble (2 for 19, 3 for 20), options length, length shorter than the fields | no |

- The LeaseSet comes from the destination's cache only
  (`LeaseSetDestination::FindCachedLeaseSet`, new). `FindLeaseSet` would start
  a lookup for a LeaseSet that expires within 5 s: an inbound datagram must
  not make the router ask floodfills for a hash the sender chose, and an
  Encrypted LeaseSet cannot be fetched by identity hash anyway (§7.10).
- The cache also holds decrypted LeaseSets under their daily store hash
  (F-1). The LeaseSet must therefore be the claimed identity's own
  (`GetIdentHash () == claimed`); a `fromhash` equal to a store hash gives
  `no_leaseset`.
- A key mismatch is final for Datagram2 too, as in `DatagramDestination`: a
  valid signature does not override a binding that contradicts it.
- The router does not know contacts. Mapping the sender to a contact and its
  `ecies_static_pub[]` (§7.6) stays with the core.

### 2.3 Framing

For protocols 19 and 20 the payload must be exactly one gzip member with the
plain 10-byte header (`1f 8b 08`, FLG = 0) and nothing after it; zlib checks
the CRC32 and ISIZE; the datagram inflates to at most 64 KiB. Anything else is
`malformed`. Reason: the client must decode the same bytes the router
checked. With a second member, trailing bytes or optional header fields, two
decoders can produce different datagrams from one payload (U4 is one such
decoder). i2pd's own encoders and the stand probe (Python `gzip.compress`)
write FLG = 0; other I2CP clients were not checked.

### 2.4 Counters and logs

- Counters per outcome on the I2CP destination.
- No per-packet log line in regular builds (as F-4): at most one Warning per
  60 s after a drop, with the totals:
  `I2CP: F-9: datagram sender check dropped N datagram(s) since last report;
  totals bound=… signed=… malformed=… no_session=… no_leaseset=…
  key_mismatch=… bad_signature=…`.
- `-DINIM_TEST_HOOKS` builds log one Debug line per checked datagram for the
  stand: `I2CP: F-9: datagram<2|3> from <b32 or -> : <outcome>`.
- The control channel is unchanged (no new event in this patch).

### 2.5 Not changed

- Protocols 6, 17, 18 and the send path (apart from U2).
- No new I2CP message type (spec v0.9: I2CP stays data plane only).
- Stock `DatagramDestination` (U1 stays as upstream 2.61.0).

## 3. Contract for the core (proposed; §7.10 / ADR-002 at the next spec revision)

1. Set `inim.requireDatagramSender = true` on the profile's session, next to
   `inim.allowlist` and `inim.requireClientAuthLeaseSet`.
2. Encode every datagram as one gzip member with FLG = 0 (stored blocks are
   fine; MLS ciphertext does not compress).
3. Sign Datagram2 over the **target's** identity hash (the specification), not
   the sender's.
4. A delivered Datagram3: the router proved that `fromhash` is the identity
   whose LeaseSet lists the static key of the delivering session. The core
   maps `fromhash` to a contact and still checks that key against
   `ecies_static_pub[]` (§7.6), as for any send.
5. A delivered Datagram2 is `bound` (signature not checked by the router) or
   `signed`. The core may verify the signature again; it has the bytes.
6. Datagram3 needs the receiver to hold the sender's LeaseSet: the copy
   bundled with the sender's own messages (E-4: it lives until that
   LeaseSet expires, about 10 min after the sender built it) or one resolved
   through b33. Otherwise it is dropped (`no_leaseset`) and the router does
   not look it up. A first message to a peer whose LeaseSet the receiver may
   not hold (enrollment, §6.5) should be a Datagram2: it carries the full
   Destination and a signature.
7. The largest `SendMessage` payload is **62 686 bytes** (one I2NP Data
   message); a larger one gets MessageStatus 5 (GuaranteedFailure). E-10
   starts from this bound.

## 4. Findings for ADR-002 (not decided here)

- "Datagram2: authenticated + replay prevention" (§7.4, [V]) holds only
  against replay to **another** Destination (the prelude). The format does not
  stop a replay to the same Destination. A third party cannot replay a garlic
  message (ratchet tags are single use), the sender can: frame ids and
  deduplication (§8) remain required.
- Cold start (seen in the first local `dg1` run, upstream behaviour): until a
  sender has the receiver's reply, each message it sends is a New Session, and
  the receiving destination accepts at most one New Session per 200 ms, from
  all senders together (`INCOMING_SESSIONS_MINIMAL_INTERVAL`); the others are
  dropped with `Garlic: Incoming sessions come too often`. A burst of first
  messages to a new peer, or several peers starting at once, loses messages;
  frame retry (§8) has to cover it, and E-3 should measure it (the first
  message there took 10 s on the loopback stand).
- Idle session (one observation, second local `dg1` run; mechanism not
  established): a session set up by a message and a reply, then 70 s without
  traffic, lost the next message at the receiver (`Flags/static section AEAD
  verification failed`, i.e. its tag was no longer known), before any F-4/F-9
  code. E-3/E-5 should check whether an idle established session loses its
  first message, and the core's retry (§8) must cover it.
- With F-9 and F-4 a delivered Datagram3 has a router-proven sender. Whether
  that is enough for control frames (§7.4 says Datagram3 alone is not) is
  ADR-002's decision after E-3.
- Size per datagram: Datagram2 adds the Destination (391 bytes for
  Ed25519/X25519 with a key certificate), 2 bytes of flags and a 64-byte
  signature; Datagram3 adds 34 bytes.
- E-3 can run on this patch: the probe builds both formats over I2CP (stand
  mode `dg1` does) and measures with the option on.

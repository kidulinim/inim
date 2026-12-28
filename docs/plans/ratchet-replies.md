# Sessions between routers: replies, order, two at a time (fork patches `0038`–`0040`)

L1 (first expert), 2026-12-28. The first two faults were found by the author of
the specification draft v0.13 while he measured streams over the router of
2026-12-22; his fixes and tests are carried over to the present base. The third
one his random talk test found in our own solution (`0024`, `0025`, since
2026-12-24 in the base).

Names as in the
[ECIES-X25519-AEAD-Ratchet specification](https://geti2p.net/spec/ecies): Alice
opens a session with a New Session message (NS); Bob answers with New Session
Replies (NSR) until her first message over the session (ES) reaches him.

## 1. What was wrong

| | What | Effect |
|---|---|---|
| R1 | Bob made the first NSR as specified, every later one with the first one's ephemeral key. The key of an NSR's payload comes from it and the nonce is always zero, so all replies of a session had one ChaCha20 keystream and one Poly1305 key. The specification wants a new ephemeral key for every reply (1g, 4a); Java I2P makes one | whoever sees two of them without the tunnel layers, i.e. the last router of Bob's outbound tunnel or the first one of Alice's inbound tunnel, has the XOR of their contents: clove headers, datagram headers, INIM's frames. A text is inside MLS and was not exposed; kinds and sizes of frames and every known or constant field were. It happens whenever Bob sends twice within Alice's first round trip: an `ACK` and a `HELLO`, or a second attempt. In upstream i2pd too |
| R2 | When a later message of a tagset came first, the key of the first one was made on the way and not kept | the first message after the handshake, and the first after every key exchange, could not be read once another had overtaken it |
| R3 | Both sides have opened a session, and each goes on sending over its own. The one the peer uses and we do not was received over for 180 s from our reply on, whatever came over it | then its tags went, and what the peer sent was lost until he opened a new one, up to a minute and a half later |
| R4 | A session the peer has replaced was ended at once | what he had sent over it and what was still on its way was lost at the next cleanup |

## 2. What is done

- **`0038` (R1).** Every NSR starts from the state after the NS and has an
  ephemeral key and session keys of its own. Alice takes the keys of the reply
  that reaches her first, as she always did; the tag of her first ES belongs to
  that reply's inbound tagset, which knows the outbound one made with it. The
  others are detached and go at the next cleanup. With a large
  `crypto.ratchet.inboundTags` only the first reply gets all tags, a later one 24,
  and the rest if it is the one taken. The 15 s in which a session has to be
  confirmed count from the first reply, as before.
- **`0039` (R2).** The first key is kept like the others.
- **`0040` (R3, R4).** Every message over a session whose tags are to go gives it
  180 s more. A replaced session is detached, not ended: nothing more is sent
  over it, and it is received over for 180 s after its last message. The same now
  holds for a session left by a reset (`keyring.remove` of a key that stays on
  the allowlist, `0024`). A key off the allowlist: all its sessions end at once, as
  before, and every message is checked against the list.

Nothing on the wire is new, so a router without the patches notices nothing: what
a reply looks like is as specified, and the keys of a session are those of the
reply that Alice took.

## 3. Criteria (fixed before the first CI run)

| # | Check |
|---|---|
| RK | `tests/test-ratchet-reply-keys` (both images), K1–K6: six replies before the first ES have different ephemeral keys and no common keystream; Alice reads all of them in any order; the session has the keys of whichever came first; nothing is left of the others after the cleanup; 800 inbound tags are made once, not per reply; nothing is left of sessions that are never confirmed |
| RO | `tests/test-ratchet-order` (both images), O1, O2: the first messages after the handshake and around the next key exchange, in many orders, both directions |
| RT | `tests/test-ratchet-talk` (both images), P1, P2: two sessions side by side for 17 minutes; a message over a session replaced meanwhile. T1, T2: 240 random talks of 40 simulated minutes, a network that loses nothing and one that loses every 20th message: whatever arrives is read |
| SY10 | `tests/test-ratchet-sync`: a session left by a reset goes 180 s after its last message |
| | V2 of the job `build` wants the three new lines `all checks passed` twice, once per image; V1 and V4 35/35. Every other unit test, every stand mode and the parts of `p4` unchanged and passing |

## 4. Measured here

| | Router of `0037` | with `0038`–`0040` |
|---|---|---|
| Six replies before the first ES | one keystream | six |
| The first message overtaken | not read | read |
| Random talks, 40 simulated minutes each | 99 of 262 000 messages not read (with `0038`, `0039`) | 0 of 771 000 |
| The same with a peer that never answers a reply (i2pd before 3.0.0.1-hardened2) | 6 of 14 000 | 0 of 128 000 |

Nine deliberate faults in the new code, one after another: each is caught by one of
the tests.

## 5. Not covered

- A list of New Sessions already taken is in memory (base,
  `test-new-session-replay`): after a restart of the router one less than five
  minutes old can be repeated once, as in Java I2P.

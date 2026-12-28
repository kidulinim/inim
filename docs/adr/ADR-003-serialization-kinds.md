# ADR-003: Serialization and INIM application kind registry

Status: CBOR profile **accepted for all INIM-own structures** (owner, 2026-12-13); frame-type registry and the INIM app-payload kind **decided for Phase 3** (lane L3, 2026-12-14, [p3-binding.md](../plans/p3-binding.md) §2, §8)

## Context
INIM-own wire structures need one canonical encoding; Marmot events must stay byte-for-byte as MDK produces them (Nostr event JSON).

## Decision (to freeze)
- INIM-own structures: CBOR with deterministic encoding. Freeze the exact profile (canonical key order, integer widths, float policy, tagged/untagged) in this ADR before Phase 2 code exists.
- Domain separation: every INIM signature covers `"INIM/<object>/<v>" || canonical_cbor(fields)` (e.g. "INIM/card/v1").
- Marmot events are carried as opaque JSON; never re-encode or normalize them.
- Frame format (§6.3): v, t, id[16], frag, body. Registry of FrameType values and REQ/RESP pairs; reserve MAILBOX_PUT/GET/ACK, KP_PUBLISH/KP_LOOKUP, HUB_JOIN/HUB_EVENT/HUB_SYNC types now (§19).

## CBOR profile (decided with F-8, 2026-12-07)
The first INIM-own wire structure exists: the control channel between the core
and the router fork (F-8, `docs/plans/f8-control-channel.md` §3). Its profile:

- RFC 8949 §4.2.1 core deterministic encoding: shortest form for every
  integer, length and count; definite lengths only.
- Map keys: text strings only, unique, in the bytewise order of their encoded
  form (shorter keys first, then byte order).
- Types: unsigned and negative integers, byte strings, UTF-8 text (validated),
  arrays, maps, `false` / `true` / `null`. No tags, no floating point, no
  `undefined`, no other simple values.
- Limits: nesting depth ≤ 8, ≤ 1 024 entries per container.
- The decoder accepts only input already in this form; non-canonical input is
  refused, never normalised.

Implementations: `libi2pd_client/InimCbor.{h,cpp}` (fork patch `0008`, unit test
`test-cbor`), `i2pd-fork/scripts/inimctl.py` (stand client, selftest T124).
Proposed as the profile for every INIM-own structure (cards, frames, §6.3);
the owner confirms or revises it before Phase 2 code exists. Signatures keep
the domain-separation rule above.

Phase 2 (lane L3, 2026-12-13) uses this profile unchanged for the profile
header `profile.cbor` and the associated data of the DB-key wrap
(`INIM/dbkey-wrap/v1`), through the Rust implementation `crates/inim-cbor`,
which passes the same vectors (RFC 8949 Appendix A, `inimctl.py --selftest`
encodings and all 31 refusals of K1–K9). The owner confirmed the profile on
2026-12-13.

## Alternatives considered (recorded 2026-12-13)

| Encoding | Deterministic bytes for signatures | Why not chosen |
|---|---|---|
| Canonical JSON (RFC 8785 JCS) | yes, with care (number and Unicode rules) | binary keys need base64; larger; number canonicalisation is a known source of interop bugs |
| TLS presentation language (`tls_codec`, as MLS itself) | yes, by construction | no field names or optional fields: every format change is a new struct version; no decoder in the fork's C++ yet |
| Protocol Buffers | no: the spec allows several valid encodings of one message | signatures over re-encoded data break |
| MessagePack | not by default; a canonical subset would have to be defined | same work as the CBOR profile, smaller ecosystem of strict decoders |
| postcard / bincode | yes for one schema | Rust-only formats; schema drift breaks silently; no C++ side |
| Nostr event JSON | fixed by NIP-01 | right for Marmot events (kept byte-for-byte); wrong for INIM frames and the router control channel |

CBOR was chosen because one strict profile already runs on both sides of
the router boundary (C++ fork, F-8) and in Rust, it carries field names and
optional fields, and its RFC 8949 §4.2 deterministic mode gives one encoding
per value.

## Frame type registry (Phase 3)
| Code | Type | Status |
|---|---|---|
| 1 | `HELLO` | defined; body `{vs, fs, mf}`; always sent as a frame of `v` = 1, and a key its reader does not know is skipped, so that nodes of all versions can read it; a name in `fs` that ends in `!` is a feature its sender cannot do without (2026-12-27, ADR-021 item 17) |
| 2 | `EVENT` | defined; body `{k, g?, m}` |
| 3 | `ACK` | defined; body `{a: [{i, l, f?}], d?}`; `l` = 0 RECEIVED (the only one that may carry `f`; an empty `f`, allowed since 2026-12-24, says that nothing is held and the sender is to try again, ADR-021 item 12), 1 DELIVERED, 2 UNREADABLE (added 2026-12-24, ADR-021 item 11; of a Welcome: it can never be joined, item 12); another level is refused |
| 4 | `KP_FETCH` | defined; empty body |
| 5 | `KP_RESP` | defined; body `{q, k}` or `{q, e}` |
| 6 | `SYNC_REQ` | defined (added 2026-12-25, ADR-021 item 14); body `{g, k, f, e, d, b, h, a?}` (`k` = 0, a comparison; `b` = `[[epoch, part, fingerprint] …]`, part 0 … 15 or 16 for all of the epoch; `h` = frame ids in a row; `a` = `[epoch, c]`) or `{g, k, w}` (`k` = 1; `w` = the frame ids wanted, in a row) |
| 7 | `SYNC_RESP` | defined (added 2026-12-25, ADR-021 item 14); body `{q, l, m, c?, e, d, n?}` or, to somebody who was removed, `{q, l, m, c?, r}`; `l` = `[[epoch, message ids, change ids] …]`, `m` = 0 nothing differs, 1 all of it, 2 more behind `c`; `n` = `[epoch, states in a row]` |
| 8, 9 | `ENROLL_REQ`, `ENROLL_RESP` | defined (frozen 2026-12-18, ADR-005 "Wire formats (frozen)"); `ENROLL_REQ` body `{v, i, n, dh, c, kb, ka, kp, r, t, nm?, nt?, sig}`, `ENROLL_RESP` body `{v, i, n, q, s, c?, sig}`; codec and vectors `crates/inim-wire` (`contact`) |
| 10 | `PING` | defined; empty body, answered by RECEIVED |
| 11 | `OFFER_STATE` | defined (added 2026-12-16, ADR-021 item 9); body `{w, n, s}` (state of a rejoin offer) or `{w}` (query) |
| 12 | `RECOVERY` | defined (added 2026-12-16, ADR-021 item 10); body `{g, r, x, k}` with `d` (request), `s` (challenge) or `s, p, sig` (grant); `s` = `{e, a, l, h, d, c}` |
| 32–36 | `MAILBOX_PUT`, `MAILBOX_GET`, `MAILBOX_ACK`, `KP_PUBLISH`, `KP_LOOKUP` | reserved for relays (§19); dropped and counted |
| 48–50 | `HUB_JOIN`, `HUB_EVENT`, `HUB_SYNC` | reserved for group hubs (§19); dropped and counted |

Frame map keys `v`, `t`, `id`, `fr`, `b`; `v` = 1 (another value:
`protocol_mismatch`, no downgrade). Codec and vectors: `crates/inim-wire`.

## INIM app payloads inside MLS (Phase 3)
INIM's own application payloads are Marmot app events of **kind 30078**
(NIP-78 application data) told apart by their `d` tag: `inim.profile.v1`
(content = the signed kind-0 event JSON, spec §5.4), later
`inim.transport.offer.v1`, `inim.transport.rotate.v1`, `inim.card.update.v1`,
`inim.read.v1` (defined 2026-12-27: content base64url without padding of a CBOR
map `{v, g?, m}`; `g` the group the messages are of, left out for the
conversation it is told in; `m` the first 8 bytes of the app event id of each
message, up to 256, in a row; ADR-021 item 15),
`inim.stream.key.v1` (defined 2026-12-29: content base64url without padding of a
CBOR map `{v, k, s, h, to?}`; `k` 32 bytes, the public Ed25519 key of its author for
one contact, `s` its number and `h` that of the receiver's key the author holds,
0: none, both up to 2^53 − 1 and `s` at least 1; `to` 32 bytes, in a group the npub
it is for; spec §7.11, vectors in `crates/inim-wire/vectors/stream.v1.json`); since 2026-12-24 `inim.blank.v1`, a message that says nothing
to read, which stands where a withdrawn one was (ADR-021 item 12; its content,
since 2026-12-25: the transport ids of the withdrawn messages, lowercase hex, a
line each, item 14; before, its epoch). One kind for all of them, so no collision with the kinds
Marmot allocates (its registry is not an allowlist); this table is the
registry of the `d` tags. The three transport payloads (frozen 2026-12-18,
ADR-005) carry as content base64url without padding of a CBOR map in this
profile: `inim.transport.rotate.v1` `{v, s, q, k?}`,
`inim.transport.offer.v1` `{v, to, k, c}`, `inim.card.update.v1` `{v, c}`.

## An answer to a message (2026-12-29)
A text can say which message it answers. That is Marmot's own form (MDK
`v0.23.0`, `AppMessageIntent::Reply`; the `q` tag as in NIP-C7), and nothing of
INIM's is added: a chat event, **kind 9**, with the two tags

```
["e", <id>], ["q", <id>]
```

`<id>` is the app event id of the message that is answered, 64 lowercase hex
digits. The other tags of a chat event stay as they are (`salt`, ADR-015); a
file (ADR-010) can be an answer too, with the same two tags beside its `imeta`.

**Whoever writes it.** The id is of a chat message (kind 9) of the same
conversation that this device has, one's own or another's; else the call is
refused (`no_such_message`) and nothing is written. A message of a conversation
that has ended cannot be answered in the one that came after it.

**Whoever reads it.**

1. The second field of the first `q` tag; without a `q`, that of the first `e`.
   Not 64 lowercase hex digits: the text is no answer, and is shown as any other.
2. The id is looked up when it is shown, among the chat messages of the **same
   conversation** and nowhere else. It may name a message that is not here: one
   the reader never had (it joined later), one that was taken back, one still on
   its way, or none at all. Then the text is an answer to a message that is not
   here. It is stored and acknowledged like every other, and nobody is asked for
   what it names.
3. **What was said is read from one's own copy.** An answer carries no words of
   the message it names, so nobody can put words into another's mouth with it.
   Whatever its text claims to quote is only text.
4. It is no receipt: whether a message was read is said by `inim.read.v1` alone.

Order, delivery, receipts, taking back and the largest size are those of a text.
A version of INIM that does not know the tags shows the text without the
reference. Answers are one level deep: Marmot's threads (kind 1111) are not
written, and an `e` or `q` in an event of another kind makes no answer.

An example (`pubkey` stands for the author; ids as MDK computes them):

```
{"id":"3d961ebd6df1f6328a0a5593d7dc6eab4c29727e727f099724e0766029f838fc","pubkey":"1111111111111111111111111111111111111111111111111111111111111111","created_at":1767225600,"kind":9,"tags":[["salt","0011223344556677"]],"content":"at six?"}
{"id":"f002415da5f8d396877f147d598bf8652b2b8e73222b1caf5f3f3085befa3046","pubkey":"1111111111111111111111111111111111111111111111111111111111111111","created_at":1767225660,"kind":9,"tags":[["salt","8899aabbccddeeff"],["e","3d961ebd6df1f6328a0a5593d7dc6eab4c29727e727f099724e0766029f838fc"],["q","3d961ebd6df1f6328a0a5593d7dc6eab4c29727e727f099724e0766029f838fc"]],"content":"yes, at six"}
```

| Alternative | Why not |
|---|---|
| The words that are answered, or a part of them, in the event | Whoever answers could change them, and the other side would show it as said; and what was taken back would live on in every answer |
| A tag or a payload of INIM's own | Marmot has one, and its clients read it |
| `q` alone, as NIP-C7 has it | MDK writes both; an answer without `e` would be a form of our own |
| Only the first bytes of the id, as in `inim.read.v1` | It saves 100 bytes, and Marmot's readers take whole ids only |

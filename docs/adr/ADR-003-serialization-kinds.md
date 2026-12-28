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
message, up to 256, in a row; ADR-021 item 15); since 2026-12-24 `inim.blank.v1`, a message that says nothing
to read, which stands where a withdrawn one was (ADR-021 item 12; its content,
since 2026-12-25: the transport ids of the withdrawn messages, lowercase hex, a
line each, item 14; before, its epoch). One kind for all of them, so no collision with the kinds
Marmot allocates (its registry is not an allowlist); this table is the
registry of the `d` tags. The three transport payloads (frozen 2026-12-18,
ADR-005) carry as content base64url without padding of a CBOR map in this
profile: `inim.transport.rotate.v1` `{v, s, q, k?}`,
`inim.transport.offer.v1` `{v, to, k, c}`, `inim.card.update.v1` `{v, c}`.

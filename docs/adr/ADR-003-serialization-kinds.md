# ADR-003: Serialization and INIM application kind registry

Status: CBOR profile **accepted for all INIM-own structures** (owner, 2026-12-13); frame-type registry still draft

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

## Reserved type table
| Type | Status |
|---|---|
| HELLO, EVENT, ACK, KP_FETCH, KP_RESP, SYNC_REQ, SYNC_RESP, ENROLL_REQ, ENROLL_RESP, PING | defined §6.3 |
| MAILBOX_PUT, MAILBOX_GET, MAILBOX_ACK, KP_PUBLISH, KP_LOOKUP | reserved for relays (§19) |
| HUB_JOIN, HUB_EVENT, HUB_SYNC | reserved for group hubs (§19) |

# ADR-020: Relay list in Marmot objects

Status: proposed (2026-12-13, lane L3) — owner decides before Phase 3.
Applies only to Path 1 of [p0-pins.md](../plans/p0-pins.md) §0 (stay on
`mdk-core` 0.8). On Path 2 (current MDK engine, Marmot v2 spec) it reduces to
one rule, see the last section.

## Why this needs a decision at all

INIM has no relays (§1). Marmot was built around Nostr relays and writes
relay URLs into its objects. Whatever INIM puts there is not cosmetic:

1. **It is frozen into every group.** The relay list is part of the group
   data extension inside the MLS GroupContext: signed group state that every
   member holds. Changing it later needs a GroupContextExtensions commit by an
   admin in every existing group. The value must be fixed before the first
   group exists (Phase 3), not discovered later.
2. **A dialable value is a clearnet leak.** If code, a future feature, a
   debugging tool or any Marmot-compatible client ever acts on the list, it
   connects to that host over the clearnet and announces "a member of this
   group is here". §1 forbids clearnet paths; §15.1 / AC-T-23 tests "group
   data contains no dialable relay". The obvious shortcut — copying a URL from
   MDK's examples (`wss://relay.example.com`, real public relays) — fails that
   rule silently.
3. **An empty list fails silently.** With MDK 0.8 (pin test P4): a KeyPackage
   with an empty relay tag is refused; a group created with an empty list
   *succeeds for the creator* but the invitee's MDK refuses the Welcome.
   Enrollment (§6.5 steps 5–6) would report success on one side and never
   complete on the other — the kind of failure that is found late and looks
   like a transport problem.
4. **Peers must agree on the exact bytes.** KeyPackage events are signed by
   the npub and Welcomes carry the list; the byte-level vectors of Phase 3
   (AC-P3-D08) and any receive-side check need one fixed value.
5. **Receive side must fail closed.** An object that carries a real relay
   URL was not made by INIM (or was edited). Accepting it would let a peer
   plant a URL that some later code path might use.

Spec §6.1 itself requires an ADR in this case ("if MDK requires a non-empty
value, record an ADR and use a value no client will try to dial").

## Decision (proposed, Path 1)

- Every relay list INIM hands to MDK (KeyPackage events, group creation,
  group data updates) is exactly `["wss://inim.invalid"]`. `.invalid` is
  reserved by RFC 6761 §6.4: resolution always fails, so no client can open a
  connection to it, and the value says what it is to anyone who reads it.
- Receive side: KeyPackages, Welcomes and group data whose relay list is not
  exactly that placeholder are refused with `relay_list_not_inim`.
- The core never reads the relay list for anything else (it is not a
  transport address in INIM).
- Tests: P3/P4 now; AC-T-23 and the Phase 3 vectors later.

## Alternatives considered

- **Empty list**: impossible with MDK 0.8 (fact 3).
- **Patch MDK to allow an empty list**: contradicts §1 ("as produced by MDK,
  unmodified") and MIP-00/02, which make the tag mandatory; the line is closed
  upstream, so the patch would be ours forever.
- **Loopback, `.onion` or `.i2p` URL**: loopback is dialable on the user's own
  machine; an I2P or onion URL looks like a real relay and would be tried by
  clients that support such relays. Only `.invalid` is guaranteed never to
  resolve.

## Large groups: relays and hubs (spec §6.6, §19)

Tier B/C groups will need relays and group hubs. In INIM those are **I2P
services** (Secret-LeaseSet Destinations with per-client authorization,
§19), not Nostr relays. Their addresses must never go into a Nostr relay
field: a `wss://` list tells every Marmot client to connect over the
clearnet, and on Path 1 the field accepts only `ws://`/`wss://` URLs anyway.

What a hub-hosted group needs in its signed state is the hubs' I2P addresses
(b33) and the policy around them, updated by admin commits — the same shape
as Marmot v2's Nostr routing component, for another transport. On Path 2 that
is an app component of its own (working name `inim.transport.i2p.routing.v1`)
with an id in the **application-owned range ≥ `0xF000`**
(`APP_OWNED_APP_COMPONENT_ID_START` in `cgka-traits`): the protocol never
assigns ids there, so INIM fixes one without upstream allocation and without
collision risk (the `0x8000…` ids are the protocol's own; INIM never picks
one of those). Registering the component upstream later is optional.
Correction of 2026-12-14: an earlier text said the id had to be allocated
upstream. Credentials never go into group state: every
member still holds its own client key for a hub (§19). Designed with
ADR-012 / ADR-016 before Phase 12; this ADR only keeps the field free of
Nostr URLs until then. On Path 1 there is no field for it at all, which is
one more reason for Path 2.

## Path 2 (current engine, Marmot v2 spec)

The v2 spec moves the relay list into the app component
`marmot.transport.nostr.routing.v1` (`0x8004`), "required only for
Nostr-routed Marmot groups", and KeyPackages no longer carry relays. INIM
groups are I2P-routed, so they carry no relay list at all. This ADR then
becomes one rule: INIM never creates `0x8004`, and refuses groups, Welcomes
and KeyPackages that require it (fail closed, same reasons 2 and 5).
E0-5 checks it: no `0x8004` (nor `0x8002` Blossom image, `0x8006` QUIC
stream, `0x8007` avatar URL) in any group E-0 creates, no URL scheme in any
KeyPackage, Welcome, commit or message [M: E-0].

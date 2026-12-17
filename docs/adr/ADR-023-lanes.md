# ADR-023: Lanes — more contacts than one Encrypted LeaseSet holds

**Status: accepted (owner, 2026-12-17: "lanes are needed — few people limit
themselves to 78 contacts").** Design by L2; implemented in Phase 4
([p4-plan.md](../plans/p4-plan.md), WP3 and WP4).

- **Spec:** v0.12 §7.2, §7.5, §6.5, §6.6 (Tier A), §7.9, §7.10.
- **Measured basis:** E-6 ([e6-results.md](../plans/e6-results.md)): an
  Encrypted LeaseSet of an INIM Destination is `711 + 40·T` bytes, T = client
  entries (the self entry included) + leases; T ≤ 82 on the pinned fork, 83
  is the network limit of the format (floodfills flood at most 4040 bytes).
  E-6 already said: beyond that, more Destinations, never a larger LeaseSet.

## Question

One Destination of a profile holds `82 − 1 − L_max` peers who may reach it:
with `L_max = 3` leases, **78**. Contacts, Tier A mesh peers (§6.6) and, before
this ADR, outstanding invitations all used those slots. The owner wants no
such limit on contacts. How does a profile reach more peers?

## Decision

A profile has one or more **lanes**. A lane is a persistent Destination of
the profile with its own keys, its own Encrypted LeaseSet (padded to the one
bucket, T = 82; App. E item 3, owner 2026-12-17) and its own tunnel pools.

1. **Lane 1** is created with the profile. **Lane n + 1** is created when a
   new peer must be placed and every existing lane has no free slot. A lane
   holds at most 78 peers (`L_max = 3`).
2. **Placement.** Every peer who may reach me is bound to exactly one of my
   lanes, recorded in `peer_auth` (`lane`). A new peer goes to the lowest
   lane with a free slot; a peer who is already bound (a contact who is also
   in a group with me) keeps its lane.
3. **Cards are per lane.** Every card I give a peer names that peer's lane
   (`dest_b33`, `ecies_static_pub[]` of the lane): the card in `ENROLL_RESP`
   and the card in a `transport.offer` addressed to that peer (§6.6; the
   offer is seen by the whole group, so the group's other members learn that
   lane's address too, and still cannot connect without their own
   approval). Different contacts may see different addresses of the same
   npub; the npub is the identity, a lane only an address.
4. **Revocation and every §7.9 step are per lane.** Revoking a peer
   republishes only its lane's LeaseSet; other lanes are untouched.
5. **No automatic moves.** A peer is never moved between lanes behind the
   user's back: a move needs a new card (`card.update`) and new credentials.
   A manual "compact lanes" may come later.
6. **Retirement.** A lane other than lane 1 that has had no peer for 24 h is
   closed: its session is destroyed and its keys are deleted (§9.3). A
   revoked peer cannot use it anyway.
7. **Cost and cap.** Every lane runs its own tunnels and publishes its own
   LeaseSet, so lanes cost battery and data (Android numbers come from E-8).
   Default cap: **8 lanes** (624 peers) on every platform (confirmed by the
   owner, 2026-12-17); desktop and
   headless can raise it in the settings, Android shows the cost before a
   ninth lane. At the cap a new contact is refused with a clear error
   (`lanes_full`), never silently dropped.
8. **Enrollment and public-link Destinations are not lanes** (ADR-005,
   decision of 2026-12-17): they hold invitation keys, not peers, and never
   carry a peer's traffic after enrollment.

## Consequences

- `I2pTransport` (§7.10) manages a set of local Destinations, not one:
  `ensure_destination()` becomes `ensure_lane(LaneId)` plus `lanes()`;
  `authorize_client` / `revoke_client` / `set_peer_allowlist` take the lane;
  `incoming()` tells which lane a unit arrived on. A unit from a peer that
  arrives on a lane other than its own is dropped (it can only be stale or
  forged).
- Each lane has its own F-4 allowlist (static keys of its peers) and its own
  key ring (credentials I hold for peers placed in that lane — I reach a peer
  from the lane the peer knows me by, so its F-4 allowlist admits me).
- The router's limits are per Destination, so lanes need no fork change.
- On Android each lane adds a client tunnel set. E-8 measures one lane;
  the per-lane cost is that figure.

## Rejected

- **A larger LeaseSet:** the floodfills of every i2pd version refuse to flood
  more than 4040 bytes (E-6, limit B); routers on 2.61.0 to 3.0.0.1 overflow
  their buffer above 4005/4041 bytes when publishing or answering (limits A,
  C). Never.
- **One Destination with a rotating client list** (only recently active
  peers listed): a listed-out contact could not reach me until listed again;
  delivery would depend on a schedule the contact cannot see.
- **One lane per contact:** the most private, but tunnels per contact make it
  unusable on phones and heavy everywhere.

## Verification

- §15.1 "Lanes" (register AC-T-31): the 79th contact is placed in lane 2;
  delivery both ways in both lanes; revoking a lane-2 contact republishes
  only lane 2 and leaves lane-1 contacts untouched; an emptied lane 2
  closes after its idle time (shortened in the test).
- Placement, card per lane and the cap are unit-tested in the core.

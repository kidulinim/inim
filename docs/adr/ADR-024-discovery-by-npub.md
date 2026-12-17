# ADR-024: Discovery by npub

**Status: accepted (owner, 2026-12-17)** — the feature, its defaults and the
trade-off below. The mechanism is L2's design; the points marked
*verify* are settled by measurement in Phase 4 WP4 (stand, with a real
attacker) before the format is frozen, and recorded here.

- **Spec:** v0.12 §6.5 (public contact link, discovery), §14.2, §15.1.
- **Builds on:** ADR-005 (public contact link), ADR-018 (the core builds
  Encrypted LeaseSets), ADR-023 (lanes).

## Question

The owner: "an ordinary person needs nothing but an npub to find another
person and write to them; whoever publishes their npub anywhere can be
reached by any INIM app." INIM has no servers, no relays and no clearnet
access. How does an npub alone lead to a way of contacting its owner?

## Facts

1. An npub is a secp256k1 key (BIP-340, as Bitcoin's Taproot keys). I2P
   addresses are Ed25519/RedDSA keys; the Encrypted LeaseSet (type 5) exists
   only for those (blinded key, sig type 11). There is no map from a
   secp256k1 public key to an Ed25519 public key whose private key only the
   npub's owner knows: that would be a homomorphism between two unrelated
   prime-order groups. So **an address computed from the npub has a private
   key everyone can compute.**
2. A floodfill accepts any type-5 LeaseSet whose outer signature verifies
   under the blinded key it carries, and keeps the one with the newest
   `published` time (i2pd 2.61.0 `NetDb::AddLeaseSet2`). For type 5 it does
   not check that `published` lies in the past (the future check exists
   only for the unencrypted LS2). `expires` is at most 65 535 s after
   `published` (≈ 18.2 h). *Verify* Java I2P floodfills, which are part of
   the same netDb.
3. The store hash of a type-5 LeaseSet is derived from the blinded key for
   the UTC day; the floodfills responsible for it change every day (the
   routing key includes the date).

## Decision

**Discovery slots.** For an npub `P` and slot `i = 0 … K−1` (K = 4), every
INIM app computes the same **discovery Destination** `D_i`: its signing key
from `SHA-256("INIM/discovery/v1" ‖ P ‖ i)` (Ed25519, sig type 7, as every
INIM Destination; its Encrypted LeaseSet is signed with the blinded RedDSA
key, type 11), its X25519 key and one client-auth key the same way. Nothing
is looked up to find `D_i`; it follows from the npub.

**The record.** The owner publishes in each slot an Encrypted LeaseSet with
DH client auth (the npub-derived client key: anyone who knows the npub can
read it, a floodfill that does not cannot) whose inner LeaseSet carries in
its properties the **discovery record**: the owner's discovery link (an
ADR-005 Invitation with `mode = link`, its own link Destination) and the UTC
day, all signed by the npub (`INIM/discovery-record/v1`).

**Finding someone.** The searcher computes the four slots for today,
resolves them, decrypts, and accepts a record only if the npub's signature
verifies and the day is today or yesterday. The first valid record gives
the link; from there it is the public-link protocol of ADR-005 (request
queue, the owner decides). A record that fails the signature check is
dropped and counted.

**What this guarantees and what not.**

| | |
|---|---|
| Impersonation | impossible: a record counts only with the npub's signature |
| Reading requests | impossible: requests go to the link Destination, whose keys only the owner holds |
| Blocking discovery of one person (DoS) | **possible**: the slots' keys are public, so an attacker who targets an npub can store "newer" LeaseSets in its slots. Mitigations below; invitations and links the person gives out keep working |
| Disclosure | anyone who knows the npub sees that it uses INIM with discovery on, and its discovery link; not when the person is online (records are published once per day, ahead of time) |

**Mitigations against blocking** (each *verify*d on the stand with an
attacker that holds the slot keys):

- **K = 4 slots**: an attacker must hold all of them.
- **Lock the day:** the owner publishes each slot's record for a day with
  `published` = the last second of that UTC day; nobody can store a newer
  one for that day's store hash afterwards. Records are published one day
  ahead, to the floodfills closest to the next day's routing key, so the
  owner is normally first.
- **Lookups ask several floodfills** per slot; any valid record suffices.
- If all slots are held by an attacker, the app says so ("discovery of this
  npub is being blocked") instead of "not found", and the owner's own app
  warns them.

**Publishing without extra tunnels.** Running four Destinations with their
own tunnels only to publish would cost battery for nothing (no traffic
arrives at a slot). Preferred: a control-channel operation of the fork that
publishes a LeaseSet the core built (`netdb.publish`, a new fork patch, F-13)
through the router's own tunnels. *Verify* first whether a slot LeaseSet
with no leases is stored and returned by i2pd and Java floodfills; if not,
the slot carries leases of the link Destination.

## Defaults and switching (owner, 2026-12-17)

- **People:** the first start asks "Let anyone who knows your npub send you
  a contact request?", explained on one screen, **"yes" preselected**.
- **Agents and headless profiles:** off by default.
- **Switching:** on and off at any time in the settings. **Off:** the
  discovery link's Destination is closed at once, so no new request can
  arrive; records already published stay in the network until they expire
  — at most until the end of the next UTC day, since records are published
  a day ahead, and up to a year where a dishonest helper keeps publishing
  (below) — but lead nowhere. **On again:** a new discovery link with
  new keys, published under the same slots; found again within minutes. An
  agent changing it is an `approval_required` action (§10.3).
- The discovery link is separate from the links a person shares by hand
  (ADR-005); switching discovery does not touch them.

## When the owner is offline: helpers (owner, 2026-12-17)

Records must appear every day, but a person may be offline for a month or a
year. The owner decided a horizon of **one year**.

- **Pre-signed records.** The owner's app gives a few of the owner's
  contacts — the **helpers**, chosen by the app among contacts that are often
  online, visible and changeable in the settings — the npub-signed records
  for each of the next **365 days** (one record per day, about 130 KB per
  helped person on each helper). Building a slot's Encrypted LeaseSet needs
  only the slot keys, which every app can compute (Facts 1); the record is
  what only the npub can sign. The owner's app renews the bundle whenever it
  is online, so the year always runs from the owner's last visit.
- **Publishing.** Each helper's app publishes the next day's record in the
  four slots, as the owner would (lock the day, a day ahead). Several
  publishers of the same day's record do no harm: an i2pd floodfill replaces
  a stored LeaseSet only by a strictly newer `published`, so it keeps the
  first copy (Java I2P: *verify*).
- **Requests while the owner is away.** A searcher's app that found the
  record keeps the link request and retries delivering it to the link
  Destination with growing intervals, for up to a year; the request reaches
  the owner when the owner's app is online again.
- **Limits.** A helper's load (how many people one app helps, what it
  publishes per day) is capped; the numbers are fixed in WP4 with the
  measured cost of a publish.
- **Switching off.** The owner's app tells its helpers to stop and closes
  the discovery link's Destination, so new requests lead nowhere at once.
  Records already given out stay valid until their day: an honest helper
  stops, a **dishonest contact can keep publishing them for up to a year**.
  They then lead to a closed link Destination. "On again" creates a new
  discovery link and new bundles.

## Rejected

- **A directory service inside I2P** (npub → link): a host that sees every
  lookup and can be switched off; the owner rejected it.
- **Publishing the npub → address map on Nostr relays:** INIM never contacts
  the clearnet.
- **A secp256k1 signature type in the fork:** the netDb's floodfills are
  stock i2pd and Java I2P; they would neither verify nor store it.

## Verification

- Register AC-P4-D10 and §15.1 "Discovery by npub" (AC-T-32): found by npub
  alone; a forged record (valid LeaseSet, wrong npub signature) is rejected;
  an attacker holding the slot keys on the stand — what each mitigation
  achieves, measured and recorded; off stops requests at once, on again
  works; agents off by default.
- Helpers (WP4): an owner offline on the stand stays findable through a
  helper; a request waits at the searcher and is delivered when the owner
  returns; switching off stops honest helpers; the helper limits with their
  measured cost.
- On the real network (WP6 b): time to find an npub; records found on
  stock floodfills.

# ADR-024: Discovery by npub — the request box

**Status: accepted (owner, 2026-12-22)**, second edition. It replaces the
edition of 2026-12-17 (a record the person published about itself, a
discovery link, helpers) as a whole; the owner approved the change, a term of
30 days by default and up to a year by choice, and left the hub for stage 12.
The mechanism was worked out by the two experts (WP3, WP4); **the format
below is frozen** with WP4 patch D10.

- **Spec:** v0.12 §6.5, §14.2, §15.1, §19.
- **Builds on:** ADR-005 (invitations, enrollment, notes of patches D4 and
  D10), ADR-018 (the core builds Encrypted LeaseSets), ADR-025 (A8, A9, E10,
  E11).

## Question

The owner: "an ordinary person needs nothing but an npub to find another
person and write to them; whoever publishes their npub anywhere can be
reached by any INIM app." INIM has no servers, no relays and no clearnet
access. How does an npub alone lead to a way of contacting its owner?

## Facts

Measured on the code of i2pd 2.61.0 with INIM's patches, 3.0.0 and `master`
(`fbae70ef`), and of Java I2P 2.14.1 (both experts, 2026-12-22).

1. An npub is a secp256k1 key; I2P addresses are Ed25519/RedDSA keys, and no
   map from the one to the other keeps the private key with the npub's
   owner. So **an address computed from an npub has a private key everyone
   can compute.**
2. An i2pd floodfill takes any type-5 LeaseSet whose outer signature is good,
   keeps the one with the largest `published`, whatever it is, and gives it
   out until `published + expires` (at most 65 535 s, 18.2 h). It compares
   neither with the day of the blinded key nor with its clock. So a record
   can be put **days ahead** (47 of 47 lookups within the term answered) —
   and nobody can "lock" a slot against others for good, but an attacker can
   lock it against us until that floodfill restarts.
3. A Java floodfill takes no type-5 LeaseSet that ends more than 16 minutes
   ahead, and its confirmation says nothing: it is sent after the check,
   whatever the outcome.
4. The store hash changes every UTC day; a floodfill that gets a record keeps
   it past midnight all the same.
5. A record about a person that leads to a Destination of that person tells
   everyone who knows the npub **when it is online**. With 15 floodfills of
   one's own, a service switched on and off often is traced to its router
   within days (arXiv 2512.15510). That is why the first edition was given up.

## Decision

**A person publishes nothing about itself. Whoever looks for somebody leaves
a request in that person's box; the person reads the box and decides.** From
its yes on, everything is the ordinary enrollment of a one-time invitation
(ADR-005).

### The format (frozen)

- **Slots.** A box is slots 0 … 7 of every UTC day. The Ed25519 seed of slot
  `i` is `SHA-256("INIM/box-slot/v1" ‖ npub ‖ i)` (`i` one byte); the day
  enters by the daily blinding of the type-5 LeaseSet.
- **Record.** A type-5 LeaseSet as long as every INIM LeaseSet (3 991 bytes
  without the store type). Its body is the standard outer layer of such a
  LeaseSet — a random salt of 32 bytes and `ChaCha20(L1K)`, `L1K` from the
  subcredential and `published` (`ELS2_L1K`, ADR-018) — around **3 851
  bytes**: three cells of 1 283 bytes and two reserved bytes, written as zero
  and not read. Whoever knows the npub can take the outer layer off; to all
  others every record looks new.
- **Cell.** A type byte and 1 282 bytes. Type 0: empty, all zero. Type 1: a
  sealed request (1 123 bytes), the rest written as zero and not read. **A
  type a version does not know is skipped by a reader and kept by a writer.**
- **Sealed request.** A one-time secp256k1 public key (32), then NIP-44 v2 to
  the owner's npub, raw bytes (1 091). The plaintext is always 1 024 bytes:
  the length of the request (2 bytes, big endian), the request, zero bytes
  (another byte there is refused).
- **Request.** A CBOR map (ADR-003 profile) of at most 1 022 bytes, exactly
  these keys:

  | Key | Content |
  |---|---|
  | `v` | 1 |
  | `n` | the seeker's npub |
  | `i` | 16 bytes: the id of the invitation and of the request |
  | `d`, `x`, `k` | as in an Invitation: the seeker's enrollment Destination, its LeaseSet keys, `ik_priv` |
  | `t` | when it was written (s). Of two requests of one npub the later counts |
  | `e` | the term, and the expiry of the invitation (s): after `t`, at most 365 days after it |
  | `nm`, `nt` | optional name and note (text rule of ADR-005) |
  | `z` | optional, not empty: extensions. **Unknown keys in it are skipped**; every other unknown key refuses the request |
  | `sig` | BIP-340 by `n` over `SHA-256("INIM/box-request/v1" ‖ CBOR)`, the CBOR of the map without `sig` and with `o` = the owner's npub |

  `o` is signed and not transmitted: the owner puts its own. A request can
  so be neither readdressed nor have its words changed. The invitation in it
  has no signature of its own; it is always one-time and `auto_accept`.
- **Budget.** Name and note together at most 488 bytes of UTF-8. The largest
  request of this version is 828 bytes; 168 bytes are kept free for a hub
  mailbox (its address, client key and queue id, ADR-012). A sender refuses
  longer texts; a receiver judges the encoded length only.

Vectors: `crates/inim-wire/vectors/box.v1.json`, checked by
`crates/ci/box-vectors.py`, written from this section.

### The seeker

One request per person looked for, at most 32 at once besides the 8
invitations to hand out; a term of 30 days unless chosen otherwise.

1. **Where and when.** The request lies in two slots of today and of each of
   the next 7 days that begin within its term, on the 4 nearest i2pd
   floodfills. 7 is a setting, not part of the format. New days are added
   once fewer than 4 are left ahead.
2. **Placing.** Read up to 4 slots; put the first copy into a free cell, or in
   place of a random one if nothing is free; the second copy only into a free
   cell of another slot. What others put stays. If floodfills hold different
   records of the same `published`, their cells are merged; what only an
   older record holds was taken out on purpose.
3. **Time fields.** `published` is the latest of 23:00 UTC of the slot's day,
   now, and the newest `published` seen + 1, within that day; `expires` =
   65 535. (23:00 and not 00:00: a record of 00:00 ends at 18:12 of its own
   day.)
4. **Reading back.** 15 s after a put the slots are read again. A copy that is
   gone is put elsewhere; a slot that keeps nothing is not tried again in
   that run. Once a day today's slots are looked after.
5. **What the seeker is told.** *Kept*: today and ahead. *Today only*: records
   of a day ahead are not kept; the request is put anew in every session and
   every 8 hours, if need be with `published` = now. *Blocked*: nothing is
   kept: "Somebody blocks looking for this person. Agree to be online
   together and press 'Look now'." No floodfill answering is none of these.
6. **Live.** For half an hour after a request is made and after "Look now", a
   record of 14 minutes also lies on Java floodfills, put again every 10
   minutes.
7. **Every cell is sealed anew**, for every day and copy. Equal bytes would
   tie the slots of different days together.
8. **The end.** Answered, withdrawn or replaced: the seeker's cells are taken
   out of every slot, and that is read back too; closed in between, the app
   goes on at its next start. After the term the user is asked "Go on
   looking?"; a renewal is a new request and takes the place of the old one.
9. While a request is open the seeker's enrollment Destination stays open.

### The owner

1. **By itself: once a UTC day**, in one go: today's 8 slots on 3 i2pd
   floodfills each, 1 to 2 minutes after the router's tunnels are ready, or
   within two hours after midnight while the app runs. A node that runs
   around the clock may read once an hour: it has no moments of being
   switched on to give away.
2. **Live.** While the screen with the own npub or the requests is shown:
   at once and every 2 minutes, 15 minutes at most in a row, on 3 i2pd and 2
   Java floodfills. After the npub was copied: for half an hour, whatever is
   on the screen.
3. **Never yesterday's slots.** After midnight nobody but the owner has a
   reason to read them.
4. **Apart.** The own slots and those of people looked for are read in
   different requests, never mixed, and when the app does it by itself at
   least 4 minutes apart. The transport picks new tunnels for each request
   (ADR-025). Otherwise one floodfill near both would learn who looks for
   whom.
5. **What is taken.** A request that opens with the own key, is signed for the
   own npub, is within its term and not from a blocked npub. Limits as for a
   link: 20 new ones an hour (more come up at the next reading), a queue of
   100 (beyond it the oldest goes). A rejected or used one is remembered by
   npub and id until its term, so that it does not come up again.
6. **Accepting** means using the invitation in the request. The seeker's node
   takes it without asking again, and from no other npub. If I look for a
   person and find its request, it is accepted without asking me: both have
   said yes.
7. **A contact that asks to be added again.** A request of somebody who is a
   contact, later than the card I hold of it, shows that it has me no more: a
   new device, or it removed me. The user is asked; nothing changes before
   the yes (ADR-005, notes 4 and 5 of patch D10: the rule holds for
   invitations and links as well). An older one is a cell somebody brought
   back, or one the wipe did not reach: it asks nothing. Without that line
   every old cell would ask about a living contact for up to a week.

### Defaults and switching (owner, 2026-12-17, unchanged)

- **People:** the first start asks "Let anyone who knows your npub send you a
  contact request?", explained on one screen, **"yes" preselected**.
- **Agents and headless profiles:** off by default. So the node reads nothing
  until the application says so.
- **Off:** the box is read no more, at once; nothing of the person remains
  anywhere, for nothing was published. Requests already shown stay for a
  decision.

## What it guarantees and what not

| | |
|---|---|
| Impersonation, changed words, a request passed on to somebody else | impossible: the seeker's signature covers all of it and the owner's npub |
| Reading a request | only with the owner's key. **No forward secrecy:** whoever kept sealed requests and later gets the owner's nsec reads them |
| Using the invitation in a request | only the person it was written for |
| Whether a person uses INIM, and when it is online | not visible to whoever only knows its npub. **An operator of floodfills near the slots**, with a table "slot hash → npub" (about 30 µs per npub), sees that the box is read and when. With 15 floodfills of 4 000 and the router's own publications of its RouterInfo it needs about 21 days to name the router of a phone used three times a day (model of 2026-12-22; an hourly reading: 8 days, the first edition of this ADR: 1 day). F-14 takes the RouterInfo away: no floodfill gets it from a phone (2026-12-25, [f14-hidden-router.md](../plans/f14-hidden-router.md)). What is left are the routers the phone connects to; their number is measured with F-14 and this model made anew with it |
| How many requests lie in a box | visible to whoever knows the npub; not from whom |
| Whether the seeker is online | visible to the person looked for while the request is open (its enrollment Destination), and to everyone who knows that person's npub for the half hour of the short record. The app says so |
| Blocking the search for one person | **possible and cheap** on i2pd: the slot keys are public. The attacker can wipe a box (put back the next day), or lock its slots with a `published` far in the future until the floodfills restart. The seeker is told. The live way by Java then needs an attacker who is there all the time; invitations and links are not touched |
| Flooding a box | possible with fresh npubs: up to 24 requests a reading. The limits hold the queue; a person who is flooded switches the box off and shares a link |
| Popular people | eight slots hold 10 to 20 seekers at once without loss; of 50, about half are seen at the first reading and nine in ten within a week. A second row of slots (8 … 23) can be added later: old versions do not look there and are not disturbed |
| A withdrawn request | may show up once more, from a floodfill that was away while it was wiped. Accepting it leads to "expired" |

**The network database used as a mailbox.** The I2P specification allows 18.2
hours for type 5 only around a MetaLeaseSet, and an ordinary LeaseSet lives
about 11 minutes. Floodfills cannot tell the difference, but Java is already
stricter than the specification, and i2pd may become so. Then the request is
kept for today only, or only live, and the app says which. That is also why
7 days ahead are not exceeded: it is the memory of other people's routers.

## Later

- **A hub that keeps a box** for a seeker who does not open the app for more
  than a week (stage 12, ADR-012). Any node can put records: the slot seeds
  follow from the npub, the cells are sealed and signed. The seeker hands
  over the seeds, a supply of sealed cells and the term, no secret; the code
  that places, reads back and merges is a module without the node's database
  (`crates/inim-node/src/keeper.rs`) and is used as it is. Such a hub learns
  that its client looks for somebody, and for whom if it has the table.
- **A mailbox for the answer**: the 168 bytes kept free in `z`. More
  important than the first: after the yes both must still be online at the
  same time once.
- **Not planned:** a common hub where seekers put and owners read. It would
  see who is looked for and when each owner is online: a directory, rejected
  below.

## Rejected

- **A record a person publishes about itself**, with a discovery link and
  helpers that publish it while the person is away (first edition): whoever
  knows the npub could tell at any moment whether the person is online, and
  a switched-off discovery could have stayed visible for a year.
- **A directory service inside I2P** (npub → link): a host that sees every
  lookup and can be switched off; the owner rejected it.
- **Publishing the npub → address map on Nostr relays:** INIM never contacts
  the clearnet.
- **A secp256k1 signature type in the fork:** the floodfills are stock i2pd
  and Java I2P; they would neither verify nor store it.
- **An unencrypted slot, or one cell per slot:** the seekers of one person
  would wipe each other's requests (with one cell, five seekers lose one in
  ten a day).
- **Reading the box every hour** on a phone: three readings a day later there
  would be 8 days instead of 21 until its router is named.

## Verification

- The format: rows BF1, BF2. The keeping of a request without a node: BK1 …
  BK4. The two nodes on the simulated network with floodfills by the rules of
  "Facts": BX1 … BX16 (docs/plans/p4-test-matrix.md, "Patch D10").
- The records byte for byte (`inim-els`): row W9, with a checker written from
  this document (`crates/ci/box-record-vectors.py`), and W11, both ways with
  i2pd's own code.
- On the stand, with the fork's `netdb.put` and `netdb.get` (F-13): the
  records rows TN1 … TN8, from npub to messages through `inimd` rows NE8, NE9
  (WP3 patch 7); the rows of AC-P4-D10 and AC-T-32, SB1 … SB10 (WP4 patch
  D10.2, CI run 51684346316; docs/plans/p4-test-matrix.md, "Patch D10.2").
- On the real network (WP6 b): the time to find a person by npub; the share
  of floodfills that keep a record put days ahead; how many of them are lost
  in a day. First run (51731325288, 2026-12-25): found after 298 s; of 18
  records one to seven days ahead 17 found after a minute, 16 after an hour;
  a day later: the scheduled runs (docs/plans/p4-results.md, "The real
  network").
- Register AC-P4-D10, §15.1 AC-T-32.

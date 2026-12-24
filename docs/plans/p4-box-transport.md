# The request box over real routers (Phase 4 WP3 patch 7)

L1 (first expert), 2026-12-24. The transport's side of discovery by npub:
A8, A9, E10 and E11 of
[ADR-025](../adr/ADR-025-core-transport-interface.md) in
`crates/inim-transport`, over the router's `netdb.put` and `netdb.get`
([F-13](f13-netdb.md)); `inimd` hands them between node and transport and
serves the methods of the search; `inim` has the commands. With it a person
is found by npub over real routers ([ADR-024](../adr/ADR-024-discovery-by-npub.md);
the node's side since WP4 patch D10.1). No change in the fork, in
`inim-node`, `inim-wire` or `inim-transport-api`; no migration.

Criteria: [p4-test-matrix.md](p4-test-matrix.md), WP3 patch 7.

## 1. The record (`inim_els::record`)

A record is a type-5 LeaseSet by its outer layer alone (ADR-024 "The
format"). `inim-els` had that layer inside the builder of the lanes'
LeaseSets; now both use the same code (`layers::close`, `layers::Outer`), and
the vectors of W5 hold it byte-equal to i2pd's.

- `seal(seed, published, expires, payload)`: the key of the slot's seed
  blinded for the UTC day of `published`; a random salt; the signature.
- `SlotDay::new(seed, day)`: the keys a reader needs; `store_hash()` is what
  the record lies under; `open(record)` checks key, lengths and signature and
  takes the layer off.

**A record opens by the day it was asked for**, not by the day its
`published` names. Whoever knows the npub has the seed, can sign with
Monday's key and write Friday into it, and i2pd's floodfills keep it. The
node has to see such a record: it is what holds the slot against it.
(`layers::open`, for a contact's LeaseSet, takes the day from `published`,
as i2pd does, and could not be used.) The payload is passed on whatever its
length; what it means is the node's matter.

## 2. The transport (`inim_transport::netdb`)

`Transport::apply_netdb` takes the actions, `next_output` gives events of
both kinds. Beside the tasks of the Destinations runs one that keeps a queue:

- **One control connection for each operation.** One that takes a minute
  holds up no other; the router sets no limit to connections. Eight at a
  time, as the router allows, in order.
- **Every action is answered, once.** What still has to be answered lives in
  one value (`Answer`); when that is dropped, whatever ended the operation,
  the missing answers go out as zeros. So this side keeps more than ADR-025
  asks of it (note 4: one under way when the connection is lost may stay
  unanswered): it is answered at once, and what the router had already said
  of other slots stays.
- **In time.** The node gives up on an answer after 90 s. An action waits at
  most 24 s for its turn and for a router (a router that starts, or starts
  again, is tried every second); an operation may take 62 s (the router
  answers within 57 s): 86 s.
- **E11 at once.** The router answers slot by slot, and so does the
  transport: what the owner looks for is shown before the slowest floodfill
  has been given up.
- **Zeros mean "nobody was reached".** All three numbers are zero then, also
  `answered_none`. A copy that does not open is neither a copy nor "none".
- A payload of another length than 3 851 bytes is not sent: its record would
  be the only LeaseSet of that length. Nine seeds, one twice, no floodfills
  or more than eight, a day beyond 2106: zeros, and the router hears nothing.

`info.node.transport` counts the operations (`netdb_put`, `netdb_get`), how
they ended (`netdb_done`, `netdb_no_tunnels`, `netdb_no_floodfills`,
`netdb_timeout`, `netdb_busy`, `netdb_lost`, `netdb_no_router`, …), records
sent and copies read: names and numbers only. Seeds and the hashes made from
them are in no log, no counter and no `Debug`; each says whose box is looked
at to whoever has a table of npubs.

These counters, like the transport's others, were copied into `info` when the
node woke; a node that slept for an hour showed the numbers of an hour ago.
They are read live now.

## 3. `inimd` and `inim`

The node's thread hands over `take_netdb_actions` with its other actions and
gives E10 and E11 to `on_netdb_event`. When the profile locks, the transport
goes and with it whatever was under way; the node takes it up again at the
next start.

| Method | Does | Answer |
|---|---|---|
| `search.start` {npub, ttl_s, name, note} | leaves my request in that person's box (30 days unless chosen otherwise, at most 365) | id, npub, state, created_at, expires_at; `accepted` without an id if that person had asked me already |
| `search.list` | the people I look for, ended searches too | the same of each |
| `search.now` {id} | "we are both online": out again at once, for half an hour also to Java floodfills | the same |
| `search.withdraw` {id} | ends it and takes it out of the box | the same, `withdrawn` |
| `box.reading` {reading} | reads or sets whether my own box is read by itself: `off`, `daily`, `hourly` | reading, read_at |
| `box.screen` {shown} | my npub or my requests are on the screen: read at once, then every two minutes for a quarter of an hour | reading, read_at |
| `box.npub_copied` | I copied my npub: every two minutes for half an hour | reading, read_at |

The states of a search are the node's: `placing`, `kept`, `today_only`,
`blocked`, `found`, `expired`, `withdrawn`. The requests themselves come with
`requests.list` (`by_npub`), their number with the event `box.requests`,
changes of a search with `search.changed`; all three were there since D10.1.
`invite.list` no longer shows the invitations inside searches: they are
nobody's to hand out, and `search.list` has them.

`inim search start | list | now | withdraw`, `inim box reading [off | daily |
hourly]`, `inim box watch [--stop]`. **The box is off** until somebody
switches it on: headless profiles and agents are found only if their owner
wants it (ADR-024), and the commands say so. A person's app asks at its first
start (Phase 7).

## 4. What is left to D10.2

The rows of AC-P4-D10 and AC-T-32 that need more than this path: seeker and
owner never online at the same time, several days, many seekers, an attacker
at the slots, two who look for each other. This patch closes no register row.
(WP4 patch D10.2: rows SB1 … SB10, [p4-test-matrix.md](p4-test-matrix.md).)

## 5. Found on the way

- **The first seconds of a search** (`inim-node`, not changed here). A person
  opens the app and looks for somebody at once; the router has no tunnels
  yet, the answers are zeros, and the node tries again after five minutes,
  the short record after ten. On the simulated network, with nobody reached
  for the first 20 s and the owner at the screen, the request is seen after
  425 s instead of 63 s: more than the five minutes of AC-T-32. Proposed to
  the second expert: while somebody waits (`live_until`) and nobody was asked
  (`asked`, `sent` 0), again after 30 s. That tells no floodfill anything.
- An `offline keys` flag in a record was refused only through its signature
  by the first form of W10; a change of the code on purpose (one of 18) was
  not caught. W10 has a well signed one now, and all 18 are caught.

## 6. Status

**Complete.** Implemented 2026-12-24 (L1) on `30c21ea`; CI run of record
[51602249037](https://github.com/kidulinim/inim/actions/runs/51602249037)
(`build-core`) on `a624338`, read by L1 in `ci-evidence`: `core` (C1–C9 ok,
356 tests) and `p4-stand` (P1–P15 ok, every stand at its first attempt)
success. TN1 … TN7 took 1 … 8 s each, TN8 53 s; NE8: the request at its owner
121 s after `search.start`, contacts 11.5 s after her yes, a text each way
within 0.6 s; NE9: wiped 49 s later. No criterion changed.

Local results of the same day, on the final code:

- Job `core`: fmt, clippy, 356 tests, the MLS vectors, the release build, the
  build on Rust 1.90; `core-evidence.sh` `C1-C9 ok`. The rows NB 25 times,
  NU1 … NU6, NU8, NU10 … NU13 three times with eight busy processes beside
  them on two cores: no failure.
- Job `p4-stand`, whole: `p4-evidence.sh` `P1-P15 ok`, every stand at its
  first attempt. TN1 … TN8 in 74 s: an operation takes 0.4 … 1.4 s, twelve
  handed over at once 6.7 s, a router started again answers after 30 s.
  NE8: the request at its owner 122 s after `search.start` (her first
  reading came seconds before the record lay there, the second two minutes
  later), contacts 13.5 s after her yes, a text each way within 0.6 s. NE9:
  wiped 48 s later, 16 records left on eight days without a cell.
- On fresh stands of their own: TN1 … TN8 five times more, NE8 and NE9 four
  times more, every row PASS.

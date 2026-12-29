# F-13 — the network database for the request box, and what it needed (Phase 4 WP3 patch 6)

Fork patches `0026` … `0030`. L1 (first expert), 2026-12-24. What the
actions A8 and A9 of [ADR-025](../adr/ADR-025-core-transport-interface.md)
stand on: the core's own LeaseSets, one for a slot of a request box
([ADR-024](../adr/ADR-024-discovery-by-npub.md)), put into I2P's network
database and read from it, through the router's control channel. A8 and A9
themselves (`inim-transport`) are patch 7 ([p4-box-transport.md](p4-box-transport.md)).

| Patch | What |
|---|---|
| `0026` | the open half of [E-7's finding 3](e7-results.md): no lookup by the identity hash of a contact |
| `0027` | a destination's first tunnels are built through exploratory ones, not through another destination's |
| `0028` | a message does not wait in the router for the next one (two faults of i2pd) |
| `0029` | F-13: `netdb.put`, `netdb.get` |
| `0030` | the router does not crash when a LeaseSet request has no floodfill left (a fault of i2pd) |

`0027`, `0028` and `0030` were found while `0029` was tried on the stand; each
is useful without it.

## 1. The operations (`0029`)

Router-level, without `dest`, next to those of
[F-8](f8-control-channel.md) and [F-6](f6-transit-policy.md); `hello` lists
fourteen operations now.

| `op` | Arguments | Answer |
|---|---|---|
| `netdb.put` | `record`: the LeaseSet, type 5, without the type byte, 108 … 4 096 bytes; `kind`: `"i2pd"` or `"java"`; `floodfills`: 1 … 8 | `sent`: to how many floodfills; `end` |
| `netdb.get` | `keys`: 1 … 8 different hashes a LeaseSet is stored under; `day`: UTC days since 1970-01-01; `kind`; `floodfills` | for every key a frame `{t: "part", id, key, copies, asked, none}`, in any order; then the answer with `end` |

- `copies`: every different one, as it is stored (the form of `record`). A
  copy whose key is another's, or whose lengths do not add up, is none.
  Signatures are the reader's to check.
- `asked`: floodfills asked for the key. `none`: of them, those that said
  they hold none. The rest of `asked` minus `none` minus the holders did not
  answer.
- `end`: `done`; `no_tunnels`; `no_floodfills` (none of the kind known);
  `timeout`; `busy`. Whatever it is, the numbers say what was done: zeros if
  nothing. An error (`ok` false) is only `bad_args`, before anything is
  built, or `stopped`.
- The day of a `record` is the UTC day of its `published`.
- An answer comes within 57 s of the request (`inimd`'s limit is 90 s).

`sent` is **sent**, not held. A floodfill that keeps a record without a
reply token does not say so, and Java I2P confirms a record it refuses
(ADR-024, facts); whoever wants to know reads.

## 2. Where a slot lies, and who is told

A LeaseSet is kept by the floodfills nearest to `SHA256(hash ‖ yyyyMMdd)`.
A router knows a part of the floodfills, the writer other ones than the
reader. So both look for the nearest before they write or read:

1. The nearest floodfills we know are asked which they know, two at a time.
   A floodfill names the three nearest that are not in the list of those we
   know already.
2. One that is nearer than the last we would take, and unknown to us, is
   learned: its RouterInfo is asked of the one that named it (it has it),
   once more of another one if no answer comes. A signature that is wrong, a
   router that is no floodfill, or a RouterInfo older than 27 hours: not
   learned, and not asked for again. What is learned stays with F-13 for an
   hour; it does not get into the router's network database.
3. When two floodfills name none that we miss, the nearest of the wanted
   kind are the ones. At most ten questions.

**The question is not the slot's hash.** A floodfill answers by its own
*today*, and a slot of another day lies elsewhere today. And whoever is
asked for a slot's hash can guess whose box is looked at (ADR-024,
"What is visible"). So a random hash is found whose routing key **today**
begins with the same 14 bits as the slot's routing key **on its day** (some
16 000 hashes, 5 ms); the floodfills around both are the same, and that hash
means nothing. The slot's hash goes to the floodfills that are asked for the
slot, and to nobody else.

**The kind** is read from the RouterInfo: the two routers give their
addresses different costs (i2pd: NTCP2 3, SSU2 8 or 15; Java I2P: NTCP2 10 or
11, SSU2 5 or 6; both use 14). A router whose costs say neither, or both, is
of no kind and is not chosen; it can still name others.

## 3. Tunnels

ADR-025, note 3: exploratory ones, never a lane's, and a pair for every
action. Here: a pool of its own for each operation, as long as the
exploratory tunnels, two builds each way at once and again every five
seconds until one stands each way; it is closed with the operation, and no
other destination builds through it (TP4). At its end stands no identity and
no key but the one-time ones: a message into these tunnels that is not an
answer opens nothing and gets no reply. Every question has its own reply key
and tag (ECIES, as the router's own lookups).

- A question not answered in 2.5 s is asked again, or of another floodfill;
  given up after 6 s. A floodfill that stays silent when asked for a slot is
  asked twice, then the next nearest is asked too, at most two of them.
- Nobody answers through a pair, or three floodfills in a row are silent:
  a new pair, at most three pairs.
- Tunnels not built in 25 s: `no_tunnels`. At most eight operations run at
  a time and three wait for tunnels; one that could not begin within 35 s is
  `busy`.

What an outsider can still see: the floodfills asked see one tunnel ask
about the up to eight slots of one A9 (as ADR-024 allows for), and the first
hop sees that the router builds tunnels.

## 4. A LeaseSet that ends (`0026`)

A destination that publishes an Encrypted LeaseSet2 is stored under a hash
that changes every day. The router asked for it by its constant identity
hash in the last five seconds of the LeaseSet it had, and for every message
after that end. Nobody publishes under that hash: the lookup never found
anything, and up to seven floodfills learned whom somebody is looking for.
Now the router remembers the blinded key a LeaseSet was found by, and asks by
that. An INIM session (`inim.requireClientAuthLeaseSet`) does not ask by an
identity hash at all: refused, counted, one line a minute in the log.

Measured (mode `nh1`, a peer whose LeaseSets live 45 s, 110 s of messages,
two a second, no `HostLookup` in between; then the peer gone for 75 s):

| | before | with `0026` |
|---|---|---|
| lookups by the peer's identity hash | 866 | 0 |
| messages that arrived | 86 of 218, 67 s without any | 219 of 219 (with `0028`) |

INIM's transport asks for the b33 before every datagram and so did not lose
the messages; the lookups in the last five seconds it could not prevent.

## 5. Whose tunnels carry the building (`0027`)

A tunnel is built through another one. A pool that has none yet took a random
one of *all* the router's tunnels, another lane's too. The last hop of the
new tunnel then sees the gateway and number of that lane's inbound tunnel:
the ones in its LeaseSet. A contact who has the LeaseSet and works with the
hop knows that two destinations are one router's, which lanes
([ADR-023](../adr/ADR-023-lanes.md)) are there to hide. Now an exploratory
tunnel is taken, as in Java I2P.

## 6. Messages that waited (`0028`)

Both faults are in i2pd's code of today and show only on a router with
little traffic, which a phone's is:

1. The threads of the tunnels, of transit tunnels and of the network
   database wait for a message without looking whether one came while they
   were busy. Such a message lay there until the next one: on the stand up to
   five seconds and more.
2. A transit tunnel's gathered messages stayed unsent if the last message of
   a batch was not a tunnel's.

Together they made several operations of every run on the stand take 3 … 9 s
instead of one. Since `0028`: 24 of 24 on whole routers, in two runs, in
0.8 … 1.2 s, the building of the tunnels included.

## 7. A crash (`0030`)

A session's request for a LeaseSet goes to the nearest floodfill. If the
session has no tunnel that reaches it, the next nearest is tried; if there is
none, i2pd used a null pointer. It takes a router that knows one usable
floodfill and a session whose tunnels are gone: a small network, or a router
in its first minutes. Seen once on the stand, in `nd1` after `ff2` was killed
(row S11): srv's router died. Now the request fails as any other that finds
nothing.

`0027`, `0028`, `0030` and the general part of `0026` will go to
[i2pd-hardened](https://github.com/kidulinim/i2pd-hardened) with its next
release; then they leave the series.

## 8. Criteria (fixed on 2026-12-24, before the first CI run)

Workflows `build-i2pd-fork` and `build-core`. No register row closes with
this patch: AC-P4-D10 and AC-T-32 need A8, A9 and D10.2.

Unit tests, in both images (`ci-evidence.sh` V2):

`tests/test-open-hash.cpp` (`0026`):

| Row | Pass criterion |
|---|---|
| OH1 | an INIM session never looks up by an identity hash; other destinations and other I2CP sessions as before |
| OH2 | an unknown identity hash in an INIM session: refused, counted, the caller gets nothing at once |
| OH3 | a cached LeaseSet in its last five seconds is still given, 200 times, with no lookup by the identity hash |
| OH4 | a destination known by its blinded key is asked for by that, in an INIM session and in another |
| OH5 | its key ring entry removed: the blinded key is forgotten |
| OH6 | an ordinary destination is not refused |

`tests/test-tunnel-build-path.cpp` (`0027`, TP4 with `0029`). Since the base hardened3 TP4 is
called TP7, for the base has a TP4 of its own:

| Row | Pass criterion |
|---|---|
| TP1 | with exploratory tunnels: always one of them, 300 of 300, three other destinations having tunnels too |
| TP2 | without: any there is |
| TP3 | exploratory tunnels that failed are not taken |
| TP4 | the tunnels of a `netdb` operation are never given to anybody else |

`tests/test-queue-wait.cpp` (`0028`):

| Row | Pass criterion |
|---|---|
| QW1 | what is queued before the wait is not waited for |
| QW2 | nothing comes: false after the time given, or when woken |
| QW3 | 40 pairs of messages a millisecond apart, 150 ms of silence between the pairs: all 80 handled, at most 4 later than 75 ms (before: 39 late) |
| QW4 | the tunnels' thread: what a tunnel gathered is sent on when another tunnel's message, a message that is no tunnel's, an expired one or none follows |

`tests/test-netdb.cpp` (`0029`), floodfills simulated behind the pair of
tunnels, which read the router's own messages and answer as i2pd does:

| Row | Pass criterion |
|---|---|
| ND1 | the kind from the costs of the addresses; 14, mixed and unknown costs: no kind |
| ND2, ND3 | the routing key of a day; a near hash shares 14 bits |
| ND4 | 4 000 floodfills, each knowing 80 % of the others, the router 25 % or 60 %: in at least 85 % of the searches exactly the nearest are found, writer and reader (who know different ones) meet in every one of 60, never more than ten questions; the same for Java I2P's when every fifth floodfill is one |
| ND5 | what is taken for an Encrypted LeaseSet |
| ND6 | put: exactly the record, under its hash, to the 4 nearest of the kind on its day (today, tomorrow, in 30 days), once each, reply token 0 |
| ND7 | get: every different copy once, `asked` and `none`; another's record and a cut one are no copies |
| ND8 | nobody but the floodfills asked for a slot sees its hash |
| ND9 | silent floodfills: asked twice, then the next nearest; all silent: three pairs of tunnels, an answer in time |
| ND10 | dead tunnels: another pair; no tunnels, no floodfills, none of the kind: zeros and the reason |
| ND11 | garbage, a wrong key, an unknown tag, an answer for another hash: no answers; the same twice: one |
| ND12 | a floodfill that was named is learned and remembered; a forged one, an old one, an ordinary router, nobody: not |
| ND13 | twelve at once: never more than eight pairs, all done; 140 without tunnels: `busy` in time |
| ND14 | the router stops: nobody is called, no tunnels are left |
| ND15 | no reply key and no tag twice; a pair for every operation |
| ND16, ND17 | the control channel: put; get with 8 keys and 8 copies of 4 096 bytes each |
| ND18 | bad arguments: refused, nothing built |
| ND19 | the end of the tunnels: the answers to the building of the pair's own tunnels go to the tunnels, once; everything else to the operation, and nothing is answered |
| LR1 | (`0030`; since the base hardened3 in its `test-leaseset-request`) a LeaseSet request of a destination without tunnels, the router knowing no floodfill, one or two: it fails, the caller is told once (before: a crash with one) |

Stand mode **`nd1`** (part 5 of the job `e1`): the records are made as a
request box's, 3 991 bytes, by identities no router has (`e1-keyhelper
box-record`):

| Row | Pass criterion |
|---|---|
| S0 | `hello` of cli and srv lists fourteen operations with the two |
| S1, S2 | cli puts a record: `sent` 2; srv reads it: one copy, the same bytes, `asked` 2, `none` 0 |
| S3 | eight keys at once: the two that exist, six with `none` 2 |
| S4 | a newer version put to one floodfill: the reader gets both, nothing was flooded |
| S5 | a record published three days ahead is kept and read |
| S6 | a record with a wrong signature: `sent` 2, and the reader gets none |
| S7 | `kind` `java`: zeros, `no_floodfills` |
| S8 | bad arguments: `bad_args` |
| S9 | each of the five reads used one reply tunnel, no two the same; no slot's hash came through any other |
| S10 | none of the ten hashes, as base64, base32 or hex, in the logs of cli and srv, at level debug |
| S11 | one of the two floodfills killed: two reads and two writes, on both routers, each end within 60 s and say what they did: with tunnels, the copy; without, zeros and `no_tunnels`; both routers go on answering. (Tunnels need two hops, and on four routers cli and srv have just the two: with one of them dead a router can be without any new tunnel for minutes. The local runs had 0 … 4 of the four operations through.) |

Stand mode **`nh1`** (part 5): a peer S whose LeaseSets live 45 s, C with an
INIM session on cli:

| Row | Pass criterion |
|---|---|
| H0 | S and C up, C resolves S's b33 once |
| H1 | 110 s of messages, two a second, without another `HostLookup`: at least 95 % arrive, no gap over 5 s, at least four new LeaseSets |
| H2 | meanwhile no lookup by S's identity hash at the floodfills, at least two of cli's by its hash of the day |
| H3 | S ends, C goes on for 75 s: still none by the identity hash, at least one by the hash of the day |
| H4 | ten messages to a destination C has no b33 of: no lookup, one line in cli's log, without the hash |
| H5 | the same from an ordinary session: the floodfills' logs show the lookups (the check can see them) |

**Three older criteria described what `0026` puts an end to** and are revised,
found by a local run of all modes, before the first CI run:

- `case6` of E-1 has a second edition ([e1-test-matrix.md](e1-test-matrix.md)).
  Its first asked for `NoLeaseSet` on every send after a LeaseSet had ended.
  Now the send is delivered, the router asks by the hash of the day, a second
  session that resolves again is served too, and nobody asks by the identity
  hash.
- `e4`, rows 2 and 7 ([e4-test-matrix.md](e4-test-matrix.md)): a lookup by a
  contact's identity hash ended with "not found" at the floodfills; now it is
  refused at home. What the session is told stays the same.

Every other row as before: the other 31 modes (`tr1`'s row 0 counts fourteen
operations instead of twelve), V1 and V4 with the series of 25, V5 with
`Tunnel`, `NetDb`, `RouterInfo`, `InimNetDb`; `f10` V9, V10; `build-core` C1–C9 and
P1–P13 with every row of WP1 … WP5.

## 9. With a real Java I2P router (2026-12-24, once, not in CI)

The floodfills of the stand are i2pd's; ND4 and ND6 only simulate Java's. So
once, by hand: the stand's four routers and a Java I2P 2.14.1 floodfill
(packages of Maven Central, `router.floodfillParticipant=true`, its address
known to all four), in a network namespace of their own.

| Asked | Answer |
|---|---|
| `netdb.put`, `kind` `java`, 3 991 bytes, published now, three times | `sent` 1 each time |
| `netdb.get` of it by the other router, with a second, random hash | the same bytes, `asked` 1, `none` 0; for the random hash `none` 1; three of three |
| `netdb.get`, `kind` `i2pd`, of the same hash | `asked` 2, `none` 2: nothing was flooded |
| `netdb.put` of a record published three days ahead | `sent` 1 |
| `netdb.get` of that one, `kind` `java`, its day | `none` 1: Java I2P does not keep it, as ADR-024 says |

So the kind is told rightly from a real Java RouterInfo (NTCP2 cost 10), the
questions and the encrypted answers work with it, and what the core puts to
Java's floodfills must be of today.

## 10. With the same patch

- **The stand's start.** Two routers on 127.0.0.1 now and then asked `ff2` for
  a connection in the same millisecond: i2pd takes one new connection from an
  address at a time, and `srv` and `cli`, started 5 s apart, look after their
  tunnels every 5 s. `cli` was refused and did without `ff2` for the whole
  run; with one floodfill left it built no inbound tunnel (local run of
  2026-12-24, `case6`, first attempt). `e1-stand.sh` starts `cli` 6.5 s after
  `srv` now.
- **`0003`**: since the move to 3.0.0.1 `make` had not rebuilt what includes a
  changed header (`-MMD` was dropped by accident). Only a local build that is
  not clean was affected; CI builds clean.

## 11. Status

**All criteria of §8 met.** Implemented 2026-12-24 (L1); CI runs of record
[51544051631](https://github.com/kidulinim/inim/actions/runs/51544051631)
(`build-i2pd-fork`) and
[51544035948](https://github.com/kidulinim/inim/actions/runs/51544035948)
(`build-core`), both on `d581f13`, read by L1 in `ci-evidence`: every job
success at the first attempt; `build` V1 … V6 ok; `e1` in five parts, 35 modes
PASS, none on a retry, `nd1` with all four operations of S11 through, `nh1`
with 219 of 219 messages; `f10` V9, V10 ok; `core` C1–C9 ok; `p4-stand`
P1–P13 ok, every stand started at its first attempt. No criterion changed
after its first CI run.

Local results of the same day, on the series applied with `git am` to the
pinned commit:

- Job `build`: both images, all unit tests, the surface and cold-start checks;
  V1 … V6 ok. `test-netdb` also under ASan, UBSan and TSan: no report; and six
  copies at once on two cores. Each of `0026`, `0027`, `0028` builds without
  those after it. LR1 without `0030`: the test crashes.
- `e1`: the 35 modes in their five parts, V7 and V8 ok. 33 passed as they
  were. `e4` and `case6` failed on the criteria §8 names and passed with the
  revised ones. One more attempt of `case6` had failed on the stand's start (§10).
- `nd1` with `0030`: 13 runs, no router died, every operation on whole routers
  done. One of them had none of S11's four operations through, which its first
  wording asked for; the row was reworded then. Before `0030` one run ended with
  srv's router dead (§7). `nh1`: every message arrived, no lookup by the identity
  hash.
- `p4-stand.sh`: WP1 … WP5, every row PASS, S1 with fourteen operations.
- `f10`: the Android library, V9, V10 ok.

`0030`, one line of code, came last: the job `build`, `nd1`, `nh1` and `e5` ran
with it, the other modes, `p4-stand.sh` and `f10` just before it.

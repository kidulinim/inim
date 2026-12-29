# F-14 — a phone's router says nothing about itself (before Phase 7)

L1 (first expert), 2026-12-25; reviewed by the second expert the same day, his
points are in. Fork patches `0031` (the hidden router) and `0032` (a RouterInfo
of now after sleep), `inimd --router-hidden`.
Sources read: i2pd 3.0.0.1 with the fork's patches, Java I2P 2.14.1.

## 1. What a router tells today

A router gives its RouterInfo (identity, keys, how to reach it, the time it was
made) to other routers. Whoever holds many of them, or asks for one again and
again, sees when a router was on. For a phone that is when its owner had it in
hand.

| Who gets it | How | How often |
|---|---|---|
| The floodfill nearest to the router's identity, and from it three more | publication | at the start, then about every 40 minutes |
| A random floodfill | i2pd sends its RouterInfo along with every search for new routers (`NetDbRequests::Explore`, "tell floodfill about us") | once or more a minute in the first hours |
| Every router it connects to | in the handshake, again every 20–50 minutes | with every new neighbour |
| Whoever asks a floodfill that has it | a lookup, or as "a router near this place" | any time |

[ADR-024](../adr/ADR-024-discovery-by-npub.md) counted it: with 15 floodfills
of 4 000 and these publications, somebody who watches a request box needs about
21 days to name the router of a phone that is used three times a day.

**`trust.hidden` of i2pd is not enough.** It stops the publication and the
search for new routers, nothing else. Without the search the router runs out of
routers it knows. It still says that it can be reached and under which address,
it connects to floodfills, and a floodfill of i2pd hands on what it got in the
handshake (`GetExploratoryNonFloodfill`, `HandleDatabaseLookupMsg`).

## 2. The hidden router (`0031`)

`trust.hidden = true`, now without `trust.enabled`. Read before the router has
an identity.

| | Rule | Why |
|---|---|---|
| H1 | Its RouterInfo is never sent to the network database: no publication, nothing along with a search | the first two rows of §1 |
| H2 | It opens sessions only to routers that publish an address of their own and are no floodfills. One place decides (`RouterContext::IsDirectPeerAllowed`), asked where a neighbour is chosen and again where a session would be opened | the third row: a floodfill would answer others with what it got. A router without an address is reached through an introducer, a third one that would learn of us |
| H3 | Lookups and the search for new routers go through tunnels only; without tunnels they wait | they would otherwise go to a floodfill directly |
| H4 | The RouterInfo it gives its neighbours has no address, port or introducer and says `U` (not reachable) and `G` (relays nothing); whatever is found out later about its address does not change that. `G` stands there from the first session on (i2pd writes it eleven minutes after the start). No peer tests: they pass the RouterInfo to a third router | what a neighbour does not get it cannot pass on |
| H5 | **No `H`** (§3) | it would name the phones |
| H6 | **A new identity at every start, in memory only** (§4) | otherwise neighbours recognise a phone from place to place |
| H7 | The last router of an inbound tunnel is one we are connected to: nobody can open a session to us. Without one the tunnel waits for the next pass (5 s) | Java I2P does the same (`selectActiveNotFailingPeers`) |
| H8 | No tunnel of two or more hops is built through a tunnel without hops; those of a lane only through its own tunnels or exploratory ones. While there is none, the lane waits | i2pd builds through whatever it has in the first seconds. Without hops: the far end of the new tunnel gets our identity as the place to answer to, does not know it, and asks the floodfills nearest to it, a publication by somebody else. Through the single hop i2pd starts with: that one router sees our IP address and at the same time the gateway that will stand in the lane's LeaseSet |
| H9 | No transit, also when asked for: `transit.set` answers `enabled: false` | nobody could reach us, and transit is the opposite of the purpose |
| H10 | While an inbound tunnel lives there is a session with its last router: one that ends is opened anew at once, then at every pass (5 s). A tunnel without it is not used for answers and not tested | nobody can open that session but us. Until then nothing arrives, and the neighbour, which soon forgets a router it cannot reach, asks floodfills for our identity (§6) |
| H11 | No profiles of other routers on the disk (`persist.profiles`) | they are the list of our neighbours; with these neighbours' logs a phone that is taken away leads to where it was |

Everything between the first and the last router of a tunnel is chosen as
before, also the order of a pool's peers (i2pd drops both in its own mode of
limited connectivity, `stan`).

## 3. Why no `H`, against the row in the specification

The row F-14 of Appendix A names "the caps flag `H` as Java I2P sets it". The
flag does two things: Java floodfills give a RouterInfo with `H` to nobody, and
nobody takes such a router for a tunnel.

- The first is not needed: no floodfill gets ours (H2).
- The second is not needed: `G` and `U` say it already.
- It does harm. i2pd knows the flag and never sets it, not even with
  `trust.hidden`. A router that is i2pd by the costs of its addresses and
  carries `H` would be an INIM phone and nothing else. Everyone it connects to
  sees its IP address, so everyone could keep a list of the addresses where INIM
  is used. Without `H` it looks like one of the many i2pd routers behind a NAT
  with `notransit`.

## 4. Why a new identity at every start

A neighbour sees the IP address and the identity. With an identity that stays,
an operator of many routers links the home, the way to work and the office of
one phone, and that without knowing INIM. Java I2P had the same thought: its
"laptop mode" changes identity when the address changes, and a hidden router
changes its transport keys after a day of being off.

Nothing in INIM hangs on the router's identity: people are found by their
Destinations. The identity, both transport keys and `router.info` stay in
memory, so a phone that is taken away holds nothing that names its router
either. The files of a time when the router was not hidden are not read and not
touched.

**Until the next start the identity stays, also from one network to another.**
On a phone a start is rare and a change of network is not: a neighbour that was
connected over the home network and is connected again over the mobile one sees
one identity with two addresses. That is the case this section is about, and it
is not closed by `0031` (found by the second expert). Fork patch `0035` closes it
([network-changed.md](network-changed.md)): when the app says that the network has
changed, or the router's own address is another one, the router takes a new identity
and builds its tunnels anew, without a restart, so that the Destinations and
their sessions stay.

What it costs: a session a neighbour still holds from before the restart is of
no use; it ends by itself. A neighbour that sees one address with a new
identity again and again can guess at "a hidden router"; behind one address of a
mobile network that is weak, and it says less than an identity that stays.

## 5. A RouterInfo of now after sleep (`0032`)

Not only for hidden routers. The time in a RouterInfo is renewed by a timer
every 40 minutes. A phone or a laptop that sleeps does not run timers, and their
clock stands still too. After hours of sleep the first thing a router does is to
connect, with a RouterInfo of before. i2pd refuses one older than 90 minutes in
the handshake, Java I2P one older than 54 minutes if the router is not
reachable: no new neighbour for up to 40 minutes. Now the age is looked at when
a RouterInfo is given to somebody. For the next release of i2pd-hardened too.

## 6. What is left to see

| Who | Sees |
|---|---|
| A router we connect to | our IP address, that it is an i2pd router that relays nothing, when it is on. Not who, not that it is INIM, not whether it is the one of yesterday |
| Many of those together | the same for the time of one start. This is what an observer needs now, in place of floodfills: with a share `f` of the routers a phone may connect to and `n` neighbours it meets one of them with 1 − (1 − f)ⁿ. For 1 % and 10, 50, 100 neighbours: 10, 40, 63 %. So `n` decides whether a phone is better off than the 21 days of §1. Measured (§8, RH4, run [51779817495](https://github.com/kidulinim/inim/actions/runs/51779817495)): 55 and 83 in an hour, an ordinary router 614 and 699. Fork patch `0035` makes it six ([network-changed.md](network-changed.md) §2) |
| A neighbour that becomes a floodfill while we are connected | keeps what it got; a hash without an address that is of no use after the next start |
| **Floodfills near our identity, when the phone is gone while somebody writes to it** | that somebody looks for that hash. The last router of our inbound tunnel still gets messages for up to ten minutes, has forgotten us after one or two (a router that cannot be reached and has no session is thrown out of its network database), and asks. Found by the second expert, seen on the stand (§9). We cannot change other people's routers; the hash comes without an address and is dead after the next start. When only the connection broke, H10 ends it |
| The provider of the phone's network | as before: connections to I2P routers. One that lets through only connections to its own routers gets no more than before: H8 has no way around |
| Floodfills near a request box | that the box is read and when (ADR-024), and nothing about by which router |

**Transit on a phone** (owner, 2026-12-25; specification §7.7). A router is
hidden or relays, never both. On a phone transit is switched on by hand and by
nothing else: charging never does it. The router then starts anew without
`trust.hidden`, and the app says before that it will be visible in the network.
The conditions of §7.7 (charging, unmetered) only pause it. In another network
the router is hidden again.

**For routers that are not hidden** the second half of H8 is left: a lane of
theirs still takes the starting tunnel when there is no exploratory one. They
will wait for one, 60 s at most; proposed as the next patch, agreed.

## 7. Where it is switched on

`inimd --router-hidden`: writes `trust.hidden = true`, `notransit = true`.
`info.transport.router` says `hidden`. Off by default on desktops and headless
hosts: they relay (§7.7), and the network needs those who do. Phase 7 sets it
for Android; the embedded router (F-10) takes the same line of configuration.

A hidden router has fewer routers to choose from, so it can stand there with
none. `info` says it: `routers` (how many it `known`, how many of them are
`reachable` for it, to how many it is `connected`) and, from a minute after the
start without a connection, `problem`: `no_routers`, `no_neighbours` or
`not_connected`, with a sentence in `detail`. The numbers come with the answer to
`transit.get`, for every router.

## 8. Criteria

Fixed before the first CI run.

**Unit tests** (`tests/test-hidden-router`, both images)

| Row | |
|---|---|
| HR1 | not hidden: identity and keys in files, the same after a restart |
| HR2 | hidden: four starts, nothing in common; no file with any of it and no profile of a neighbour; the files of a router that was not hidden stay byte for byte, and are used again when it is not hidden any more |
| HR3 | hidden, with both transports published in the configuration: no `host`, `port`, introducer; `U`; no `R`, `f`, `H` |
| HR4 | the same after "reachable", an address, a port, an introducer, "firewalled" |
| HR5 | sessions allowed to a router with an address that is no floodfill; not to a floodfill, not to one with introducers |
| HR6 | of 400 neighbours chosen from a network database of 60 floodfills, 20 relays and 20 with introducers: relays only; the hop after them may be any |
| HR7 | transit asked for: `enabled: false`; of 100 routers it knows the router counts the 20 it can connect to |
| HR8 | two hops through a tunnel without hops: refused; one hop: allowed. A lane's tunnel through the lane's own or an exploratory one: allowed; through another lane's or one of the router's first: refused |
| HR9 | not hidden: the opposite in each of HR3 … HR8 and HR11 |
| HR10 | after 1 and 5 hours in which no timer ran a RouterInfo given away is of now (`0032`; since the base hardened3 in its `test-router-info-age`) |
| HR11 | an inbound tunnel without a session with its last router is not given to anybody |

**Stand mode `hr1`** (3 floodfills, 8 relays, tunnels of 2 hops, NTCP2 and
SSU2; two floodfills and four relays are stock i2pd 2.61.0 and 3.0.0.1)

| Row | |
|---|---|
| 0 | the control: the same router, not hidden: all three floodfills hold its RouterInfo, and its identity is the same after a restart |
| 1 | hidden: exploratory tunnels both ways within 60 s of the start, and in every minute after that, for 12 minutes (tunnels live ten) |
| 2 | no floodfill ever has its RouterInfo or a session with it; none has its identity in its log (its sessions are whole here; when they are not: HD2) |
| 3 | the routers that know its identity are exactly those it has opened a session to |
| 4 | what they hold of it: no `host`, `port`, introducer; `U` and `G`; no `R`, `f`, `H` |
| 5 | started with half of the relays it knows all of them at the end |
| 6 | started again, over SSU2 alone: another identity; neither is found in any file of its data directory, as text or bytes; no profile of a neighbour |

**`inimd`** (`p4` job, part `hidden`, on the network of `hr1`; Alice's router is
an ordinary one, Bob's is hidden)

| Row | |
|---|---|
| HD1 | an invitation; ten texts each way and one of 20 000 characters, before and after a restart of the hidden one: nothing lost, nothing twice; the floodfills learned Alice's router and nothing of his; his router had two identities |
| HD2 | his connections all end at once, three times (a phone that goes from one network to another): a text each way sent at that moment is there within 20 s. Then his network is gone for five minutes and a text each way is written meanwhile: both are there within 180 s of its return, then ten each way and the long one. Written down, not a condition: the times, and how often floodfills were asked for his identity meanwhile. No floodfill ever has his RouterInfo |
| HD3 | a hidden router whose first peers are floodfills only: `info` says `no_neighbours` within 120 s |

**The real network** (`real-net`, a second job with both routers hidden; steps
as before)

| | |
|---|---|
| RH1 | RN1, RN2, RN6 and RN12 as for routers that are not hidden: met by invitation, ten texts each way, none lost, none twice |
| RH2 | how long until the first LeaseSet (RN1), beside the other job's number |
| RH3 | how many routers it knows after 5, 30 and 60 minutes (RN13) |
| RH4 | how many different neighbours in an hour (RN13, both jobs) |
| RH5 | of the routers it came to know: how many say `U`, `U` and `G`, and both without an introducer, as a hidden one does (RN13): whether "one of many" in §3 is true |

F-14 is closed with HR1 … HR11, `hr1`, HD1 … HD3 and one real run with RH1 `ok`.
RH2 … RH5 are numbers, not conditions.

## 9. What was tried before this text

A prototype of `0031` and `0032` on a loopback network of 3 floodfills and 8 to
10 relays, tunnels of 2 hops, 25 December 2026:

| | Floodfills that know the router | Others that know it | Tunnels |
|---|---|---|---|
| not hidden, 4 min | 3 of 3 | 4, one of them without a session with it | in 3, out 4 |
| hidden, 24 min, two starts, NTCP2 | 0 of 3 | 7 and 6, all of them its neighbours; two identities, nothing in common | in 14, out 18, none failed |
| hidden, 8 min, NTCP2 and SSU2 | 0 of 3 | 5, all of them its neighbours | in 4, out 5, none failed |

It showed two things the reading had not: the missing `G` in the first eleven
minutes (H4), and ten seconds lost at the start because a pool waits for its
next turn when there is no session yet (H7: now the next pass).

## 10. Results of the patch, before CI

Machine: 2 cores, loopback, 25 December 2026; both images built clean from the
pinned base with the whole series, every unit test in both.

| | |
|---|---|
| `test-hidden-router`, both images | HR1 … HR11, 2 481 checks |
| `hr1`, 12 minutes, two floodfills and four relays stock | rows 0 … 6 in five runs: 143 to 146 tunnel tests answered, no minute without one; 3 to 5 routers knew the hidden one, all of them its neighbours; no floodfill. Row 7 is `0033`'s ([leaseset-renewal.md](leaseset-renewal.md)) |
| HD1 (six runs) | first LeaseSet after 44 … 65 s, met in 34 … 53 s, every text once |
| HD2 | below |
| HD3 | `no_neighbours`, "of the 3 routers it knows none …", 60 to 63 s after the start |
| `real_net` rehearsed on the network of `hr1`, both routers hidden | every step ok; 7 and 8 neighbours |

**What H10 does** (HD2, all connections ended at once, three times a run; seconds
until a text to him was there):

| | 1 | 2 | 3 |
|---|---|---|---|
| without H10 | 10.2 | 45.5 | 3.6 |
| with it, first run | 0.0 | 0.0 | 3.8 |
| second | 3.6 | 3.6 | 0.0 |
| third | 3.1 | 0.1 | 3.1 |
| fourth | 2.6 | 0.0 | 3.6 |

After five minutes without a network: his first inbound tunnel and LeaseSet 7 s after
its return, the texts written meanwhile after 19 … 55 s; that is the pace at which the
two nodes ask each other (P5.3). In that run floodfills were asked for his identity 9
to 18 times and had it never; the second expert's finding (§6) is that number.

**Faults put into the code**, one at a time, 18: 17 found by the row they belong to (the
last router's session not looked at: HR11; a lane built through any tunnel, two hops through
none: HR8; profiles kept, the old identity, its keys or `router.info` on the disk, transport
keys kept: HR2; any router or any floodfill as a neighbour: HR5, HR6; no `G`, no `U`: HR3; an
address published later, an introducer: HR4; transit on request, the count of routers: HR7).
The eighteenth, "firewalled or reachable is taken note of", changes nothing: every place that
would act on it asks for itself.

One crash was found and removed on the way: a tunnel gives up its configuration when it is
built, and with it the names of its routers were looked for in the wrong place (H10). The unit
row did not see it, HD1 did, 17 s after a start.

## 11. CI and the real network

**Complete** 2026-12-26. HR1 … HR11 in both images and `hr1`: CI run of record
[51812707375](https://github.com/kidulinim/inim/actions/runs/51812707375); HD1 … HD3:
[51812659886](https://github.com/kidulinim/inim/actions/runs/51812659886), both on `a5f3fb6`.
The real network (`real-net`, both jobs side by side, on `901c0f5`):
[51779817495](https://github.com/kidulinim/inim/actions/runs/51779817495).

| | Not hidden, Alice and Bob | Hidden, Alice and Bob |
|---|---|---|
| RH1 | ok | ok: met by invitation, ten texts each way, none lost, none twice; a text 10.6 s (9 of 10), 46 s at most |
| RH2, first LeaseSet | 66 and 105 s | 32 and 84 s |
| RH3, routers known after 5, 30, 60 min | — | 301, 1 074, 1 570 and 422, 1 125, 1 676 |
| RH4, neighbours in an hour | 614 and 699 | 55 and 83 |
| RH5, of the routers it came to know | — | 564 and 661 cannot be reached; 46 and 54 of them relay nothing too; 1 and 0 have no introducer either |

RH5: "one of many" in §3 is true for a router that cannot be reached, and nearly
wrong for one without an introducer: a router its neighbours look at closely is
recognised as a hidden one, not as INIM's. Only its neighbours get to look, and
fork patch `0035` makes them six. RH4 is the number that patch is for.

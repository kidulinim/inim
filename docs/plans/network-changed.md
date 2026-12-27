# A phone in another network, and the few routers that see it (fork patches `0034`, `0035`)

L1 (first expert), 2026-12-25. The two steps after [F-14](f14-hidden-router.md)
that were agreed with the second expert, before Phase 7: a new identity when the
network changes (§4 there), and a few first routers (§6 there). All of it is for
a hidden router, except the command `network.changed`, which every router knows,
and `0034`, which is for every destination.

The second expert read the design before the patch went out. From that: G4, a
name for a mobile network, the ten seconds in which the name may come, IPv6, and
the whole of §3a.

## 1. What was open

| | Measured or read |
|---|---|
| A neighbour sees one identity at home, on the way and at work | F-14 takes a new identity at a start, and a phone starts rarely |
| Too many neighbours | on the real network 55 and 83 in an hour (an ordinary router: 614 and 699; run [51779817495](https://github.com/kidulinim/inim/actions/runs/51779817495)). Whoever runs 1 % of the routers is among them with 42 and 57 % |
| Slow after a start | the first LeaseSet of a hidden router's destination after 13 to 37 s on a network without any delay |
| Contacts go on writing to the old place | a LeaseSet is kept for up to ten minutes; after a change of network a text to somebody who says nothing himself did not arrive in three minutes |

## 2. First routers

The first router of each outbound and the last of each inbound tunnel is one of
**six**, for as long as we are in one network. Nobody else ever gets a
connection from us (`RouterContext::IsDirectPeerAllowed`, the one place that
decides since F-14).

| | Rule | Why |
|---|---|---|
| G1 | Those a hidden router may connect to (F-14, H2), not congested, no two of one /16 network or family | one operator should not have two places |
| G2 | Fast ones first (`P`, `X`, then `O`) | a small Java router takes four tunnels from one neighbour in 220 s, one that relays 2 000 takes twenty (`ParticipatingThrottler`). All of ours go through six: a start and a search are 20 to 30 in that time |
| G3 | The order is a hash of the network's name and the router's identity | **in the same network it is the same six again**, as far as they are there, and nothing has to be kept: a phone that is taken away does not say who they are |
| G4 | All networks without a name count as one, until the router stops: the same six. In its next run others | each six more is one more chance for whoever runs a fast router and is also one of our contacts: with both ends of a connection he needs only the times to put our address and INIM's together. In a week with ten changes a day a phone would meet 391 routers with others each time, 18 with the same (FR7) |
| G5 | Sessions with all six are opened at once | tunnels are built a second after a start |
| G6 | Tunnels go to them in turn | no one gets many; tunnels built together have different ones, so they do not fail together |
| G7 | One that does not answer in 15 s, is gone for 60 s, or through which eight tunnels one after another were not built is replaced, if others are there; not taken again for half an hour | |
| G8 | When none of them answers it is the network, and they stay. If none has ever answered: the first six and others in turn, never more than six at a time | otherwise a phone in a tunnel would go through all routers there are, and all of them would see it when it comes out |

**Why the same ones at home.** Our address at home is the same every day, so a
neighbour there learns nothing new from seeing it again. Another six each time
would show it to all of them in the end. In another network they are others: the
same six would see the same phone come and go from place to place.

**And in a mobile network**, where the address is another one several times a day?
The same ones too, by the operator's name: they may recognise the phone when it
comes back, but there are six of them and not four hundred (G4).

**Six and not two or three**, as Tor has it: Tor builds a circuit in minutes and
keeps it, we have a dozen tunnels of ten minutes, and G2 is the limit.

| Whoever runs this share of the fast routers | is among six | among 55 | among 83 |
|---|---|---|---|
| 1 % | 6 % | 42 % | 57 % |
| 5 % | 26 % | 94 % | 99 % |

Numbers of FR7 (1 200 routers, up 20 hours and down 14 on average): 12 to 15
different ones in a day without a break; in 30 evenings of four hours at home 17
to 19, without the network's name and with a new start each evening 189 to 208.

## 3. Another network

`network.changed` {`network`: a name, 1 … 128 bytes, optional} on the control
channel; the answer, `new_identity`, comes when it is done, after about 10 ms.
In this order:

1. All tunnels of ours end, in their own thread: pools stay, nothing is sent
   through an old one any more. Transit tunnels stay.
2. The transports stop, without a word to anybody. What still waited to be sent
   is thrown away: it was for old neighbours and would show them the new
   identity.
3. Hidden: new identity, new transport keys, new port, new first routers.
4. The transports start with the addresses of this network, sessions with the
   first routers are opened, tunnels are built, each Destination's in its time
   (§3a).
5. Its new LeaseSet: published at once, and sent to everybody it has heard from
   in the last ten minutes, spread over two seconds. Since `0037` also to those
   whose own LeaseSet has ended here ([silent-path.md](silent-path.md) §4).

Destinations, their keys and their sessions with contacts stay.

**The name** is any text. Phase 7 gives one that says nothing by itself, a hash
of the network's own name with a secret of the profile: at home always the same.
In a mobile network the name is the code of the operator whose network the phone
is in, hashed the same way.

**The old identity must not be seen from the new address.** The app may be late,
and i2pd opens a lost session again within seconds. So a hidden router looks
itself: SSU2 is bound to the address it started with (the system refuses to send
from an address that is gone), and before any connection, and every five seconds,
it asks the system which address it would use now. Nothing is sent for that
question. Another address:

| | |
|---|---|
| no network has had a name since the start | it changes by itself, at once |
| they have had names, so somebody is there who knows them | it ends everything and says nothing more. The name has ten seconds to come. If it does not: on without a name (G4), or, if the address is the one of before again, with the name of before |

**IPv6.** For privacy the system changes the second half of its address by itself,
usually once a day, at home too. That is no other network: only the first 64 bits
are compared. When the address SSU2 is bound to is gone, the router begins anew in
the network it is in, with the same six.

Not seen by that: two networks that give the same private address, as two homes
with the same kind of box. That is what the command is for.

## 3a. Not all Destinations at once

A phone has up to a dozen Destinations: lanes, the one for invitations, public
links. Their LeaseSets say in the open when they were made. If all of them came in
the same second, and again in the next network, whoever sees some of them at the
floodfills would know after two or three changes that they are one phone; so would
two contacts from different lanes who compare. And whoever has a public link could
look at its LeaseSet and see when its owner left the house.

So a Destination has no tunnels, and with that no LeaseSet, until

| Destination | its time |
|---|---|
| it has heard something in the last two minutes | at once |
| it wants to send something | then at once |
| otherwise | after 5 to 60 s, each at random |
| `inim.quietMove` (a session option; INIM gives it to public links) | when its next LeaseSet was due anyway, 450 s after its newest tunnel (`0033`). In what floodfills hold there is no trace of the change. If that time is over already: 60 to 300 s |

It is the tunnels that wait and not only the LeaseSet: a contact sees in it when
they were built. The price: who writes to somebody that has been silent finds him
up to a minute later. A request to a public link may wait for up to seven and a
half minutes, and is repeated (P5.3).

Not covered: a start, and a network that is back after it was gone for longer than
tunnels live. Then all of them come at once, as before. Starts are rare, and the
places of the LeaseSets at the floodfills are others each day.

## 4. A LeaseSet as soon as possible (`0034`)

For every destination, also for the next release of i2pd-hardened.
[leaseset-renewal.md](leaseset-renewal.md), section 6.

## 5. What is left to see

| Who | Sees |
|---|---|
| One of the six | our address, that a hidden router is there, when; in the same network again every time we are there. Not that it is INIM, not who |
| One of the six who is also our contact, or a floodfill of ours | can put the two together by the times. That is why there are few of them (G4) |
| Whoever has a public link | that all tunnels in its LeaseSet are of the same age: a start or a change, some time in the last minutes. Whoever asks by a request sees that there is no answer |
| The provider of the network | connections to six I2P routers, at home the same six. It sees more than that anyway |
| One that lets through only connections to its own routers | gets to be all six, as before |
| Two of the six in different networks who compare | two identities, ports and keys with nothing in common; the time at which one ends and the other begins |

## 6. Criteria

Fixed before the first CI run.

| Row | |
|---|---|
| FR1 … FR8 (`test-first-routers`, both images) | G1 to G8, a clock that is set, and the numbers above |
| NC1 (`test-network-changed`, both images) | hidden: identity, keys and port are others, the RouterInfo is that of a hidden router with the same bandwidth, the network database knows the new one as ours and not the old one, references to the old hash stay valid. Not hidden: all of it stays |
| NC2 | the same name, the same first routers; another one, others; without a name always the same |
| NC3 | no tunnel of ours is left, nothing goes through one somebody still holds; pools and transit tunnels stay |
| NC4 | what was given to the transports before goes to nobody after it, 200 times 20 messages |
| NC5 | 60 changes while four threads read and send |
| NC6 | asked for twice at once: both are answered |
| NC7 | nobody says anything and our address is another one: a new identity, no session with the old one; no address at all: nothing changes |
| NC8 | the same where networks have names: silence at once; the name comes: one change, not two; it does not: after ten seconds; the address of before is back: with the name of before |
| NC9 | IPv6: another second half, nothing; the address in use gone: a new identity, the same first routers; another first half: another network |
| LP1 … LP4 (`test-leaseset-publish`, both images) | leaseset-renewal.md, section 6 |
| LP5 | a Destination that waits builds nothing, until its time is over or somebody sends |
| SY14 (`test-ratchet-sync`, both images) | the times of §3a |
| T10 (`test-transit`) | the command's arguments |
| `hr1`, row 8 | a hidden router's destination is at the floodfills within 15 s after two starts; after three changes (home, office, home) 5 to 80 s, for nobody has talked with it; each change is answered within 2 s with a new identity. One with `inim.quietMove`: no new LeaseSet for 425 to 500 s, as if there had been no change |
| `hr1`, row 9 | at most seven routers learn each identity (six at a time), at home the same ones again but for one at most; no floodfill |
| HD4 (`p4`, part `hidden`) | Bob's inimd goes on, his router is told of the office, home, the office, home. At the office a text each way within 60 s. At home he writes nothing: a text to him arrives within 60 s if they talked just before, within 180 s after a silence of 140 s. Row 9 for each identity; then ten texts each way and the long one, nothing lost, nothing twice |
| HR1 … HR11, `hr1` rows 0 … 7, HD1 … HD3, all other modes and parts | as before |
| `real-net`, the hidden part | written down, not a condition (RN13): neighbours in an hour (before: 55 and 83), six and those that took the place of one that went; how often a first router declines a tunnel. If hardly ever, four are enough: at 5 % that is 19 % and not 26 |

## 7. Results before CI

Machine: 2 cores, loopback, 25 December 2026.

| | |
|---|---|
| Unit rows, both images, a clean clone with all 31 patches | 30 tests twice, all passed in the end: LP4 failed twice, both times the test's fault (made-up floodfills refuse at once, and more happens in a moment than it allowed for); mended, then 24 times of 24, side by side |
| FR7 | 12 to 15 neighbours in a day without a break; 17 to 19 in 30 evenings of four hours in one network, 189 to 208 without its name and with a new start each evening. A week with ten changes a day: 18 with the operator's name, 391 with others each time |
| Faults put into the code, one at a time | 68, 66 of them found by FR, NC, LP, SY14, P5, SI, HR or T10. Two not, for they change nothing: outbound tunnels still being built are not cleared at a change (they were dropped already, nothing goes through them, and they end by themselves); an I2CP session removes whatever has its id (`0036` gives nobody the id of another) |
| `hr1`, all rows | rows 0 … 9 OK. Row 8: at the floodfills 4 to 6 s after a start; after a change 6 to 51 s, as nobody talks with it; the one with `inim.quietMove` 458 s without a new LeaseSet through three changes, as without any. Row 9: exactly six routers learned each identity, at home the same six again, no floodfill |
| HD1 … HD4 | passed. HD4: at the office a text to him after 2.6 s, from him after 5.7 s; at home, where he writes nothing, to him after 3.0 s; at the office again 8.8 s both; at home after a silence of 140 s to him after 18 s, for his tunnels waited (§3a). Five relays learned each identity, at the office and at home the same five as before |
| Found on the way | the port was 0 after a change; `NTCP2Server::Stop` walked its sessions while its thread still ran (a crash, also in i2pd itself); a text to somebody who only listens did not arrive within three minutes, because his contact's router kept the old LeaseSet; the router's own look whether floodfills have its LeaseSet ended the wait of §3a (row 8 of `hr1`), so now only the client does; two I2CP sessions with one id (`0036`) |
| ThreadSanitizer, NC1 … NC9 | one race in `0035`, mended: `Transports::Start` lets its thread begin before the servers are there. What is left are flags and patterns of i2pd itself; no crash |

## 8. CI

| Run | |
|---|---|
| [51983215973](https://github.com/kidulinim/inim/actions/runs/51983215973) (`5c7601e`) | everything passed but mode `lsq1`, whose probe counted too late ([i2cp-ls-update.md](i2cp-ls-update.md), amendment of 2026-12-26) |
| [52006483813](https://github.com/kidulinim/inim/actions/runs/52006483813) (`b34fac3`) | red in the unit tests: `test-network-changed`, regular image, the child with names (NC8, NC9). The router's code was that of the run before |
| [52020755082](https://github.com/kidulinim/inim/actions/runs/52020755082) (`194f291`) | `build-i2pd-fork`: passed, 31 patches, both images, all modes, none repeated |
| [52020755074](https://github.com/kidulinim/inim/actions/runs/52020755074) (`194f291`) | `build-core`: C1 ... C9 passed with 507 tests, P1 ... P18 but P14: row TN5, a record that runs out at 23:10 UTC ([p4-test-matrix.md](p4-test-matrix.md), 2026-12-27) |
| [52123303624](https://github.com/kidulinim/inim/actions/runs/52123303624) (`d8f0c42`) | `build-core`: C1 ... C9 passed, P1 ... P18 but P15: row NE9, whose number of records hung on how soon a request was found ([p4-test-matrix.md](p4-test-matrix.md), 2026-12-27) |

**The second one** was the test's fault. It polled two things a change does one
after another. A pause first says that the transports do not run, then ends the
sessions; in between the test read "not running" and still counted peers. A
change has the new identity before the transports run again. With seven copies
side by side on two cores 7 of 14 failed, five in the first way, two in the
second. And "for seven seconds" was seventy turns of a loop: there it took up to
9.6 s, and after ten the name is not waited for any more.

Now the test waits for the end of what the tunnels' thread is at before it
reads and measures with the clock. What has to come some time has 40 s; what has
to come at once has nine, one less than the wait for a name; and new, the change
without a name comes at the earliest ten seconds after the other address. No row
changed, and no code of the router: its binary, built with these patches, has
the SHA-256 of the one in run 51983215973.

| Check | |
|---|---|
| seven copies on two cores, three times | 21 of 21 |
| five copies on one core, twice | 10 of 10 |
| the other 29 unit tests, three times each beside eight busy loops on two cores | 87 of 87 |
| a clean clone with all 31 patches, both images, all unit tests | 60 of 60 |
| 14 faults put into the code this test is for, one at a time | 13 found. Not found: eight seconds for the name instead of ten, for the address is looked at every five |

The workflow writes the unit tests' stderr into build.log too: a check that
fails says there which one it was. In that run it was not in the record.

### The commit on `main`

No single run is green in every part, and `main` moves to this commit all the
same, by decision of the first expert. All that is the program has been the
same since `5c7601e`: after it only tests, the probe of the stand, one workflow
and documents changed, and the router built from the patches is the same file.
Each part has passed on it:

| Part | Passed at |
|---|---|
| `core`, C1 ... C9 | `5c7601e`, `194f291`, `d8f0c42` |
| `p4`, P1 ... P18 | `5c7601e` |
| `build-i2pd-fork`: unit tests of both images, all modes | `194f291`; router SHA-256 `f0a951be...` as at `5c7601e` |
| `real-net`, `real-net-hidden` | `5c7601e` |

What failed in the four runs were four checks, one a run (`lsq1`, a unit test,
TN5, NE9), each mended with its cause shown. The run of this commit is the confirmation, not the gate.

# A LeaseSet that was missing for half a minute every ten minutes (fork patch `0033`)

L1 (first expert), 2026-12-25. Found while reading a red run; design, criteria,
results. For every router, also for the next release of i2pd-hardened.

## 1. What happened

CI run [51747309543](https://github.com/kidulinim/inim/actions/runs/51747309543)
(`p4-stand`, Phase 6 patch P6.2a on `d861048`) failed in row SD9 of WP4: a
requester could not resolve a public contact link. That patch touches nothing
on the way. The routers' logs of the run:

| Time | |
|---|---|
| 07:59:40 | the link's tunnels are created; its LeaseSet is stored: it ends 600 s later, at 08:09:40 |
| 08:08:53, 08:08:55 | both floodfills drop it |
| 08:09:10 … 08:09:17 | six lookups: neither floodfill has it |
| 08:09:10 … 08:09:25 | the time at which the tunnels' successors are due |

## 2. Why

| Constant of i2pd | Seconds after a tunnel was created |
|---|---|
| a lease ends (`TUNNEL_EXPIRATION_TIMEOUT` − `TUNNEL_EXPIRATION_THRESHOLD`) | 600 |
| a floodfill drops the LeaseSet whose newest lease this is (`LEASE_ENDDATE_THRESHOLD`) | 549 |
| a tunnel's successor is built (`TUNNEL_RECREATION_THRESHOLD`, looked at every 15 s) | 570 to 585 |

So a LeaseSet is missing from 549 until its successor is stored. It happens when
all inbound tunnels of a destination are of one age, as after every start: any
younger one brings a new LeaseSet. If the build of the successor fails, which is
common on the real network, nothing is tried again until the old tunnel has
ended, and the gap is longer.

Whoever has the LeaseSet in his cache writes on. Who has not finds nobody: a new
contact, somebody who comes back, and also a contact in the middle of a
conversation, whose copy ends at 600.

## 3. The change

A pool looks at its newest inbound tunnel. From 450 s on it builds one more, in
place of its oldest, and tries again every 15 s until one is there: twice with
the same routers (a path that is known to work, and nobody new who sees it),
then with others. Six attempts before 549.

- If two attempts get through, the oldest tunnel ends without a successor. The
  number of tunnels stays what it was.
- After the first round the tunnels of a pool are of different ages, and stay so.
- Not for exploratory tunnels and those of `netdb.put` and `netdb.get`: they have
  no LeaseSet.
- It costs about one tunnel build more in ten minutes for each destination, and a
  LeaseSet about every four to seven minutes in place of every ten. Its times say
  nothing new: they are those of its tunnels, as before.

**Not chosen.** A longer life in the LeaseSet: its leases would not live longer,
and an Encrypted LeaseSet with another life than everybody's would name INIM. A
smaller `TUNNEL_RECREATION_THRESHOLD`: every tunnel of every pool would be
rebuilt earlier, and a failed build still not tried again.

## 4. Criteria

Fixed before the first CI run.

Since the base hardened3, which has them, TP5, TP6 and TP7 are called TP4, TP5 and TP6 there,
and what TP7 says of the tunnels of one operation is TP8.

| Row | |
|---|---|
| TP5 (`test-tunnel-build-path`, both images) | two hours of a pool with two inbound tunnels: its newest is never older than 465 s; two tunnels at any time that will get a successor, also when an attempt more gets through |
| TP6 | a tunnel that cannot be built: no attempt before 450 s, then one every 15 s, five until 545 s; one tunnel is given up for it |
| TP7 | exploratory pools and those of one operation: none |
| `hr1`, row 7 (12 minutes) | a destination of the fork's router: its LeaseSets reach the floodfills at least twice, never 549 s or more apart. The same of a stock router (i2pd 3.0.0.1) is written beside it |
| all stand modes of `e1`, all parts of `p4-stand` | as before |

Row 7 counts a destination's LeaseSets as they arrive at the floodfills; one within a
minute after another brings the same tunnels and is not counted.

## 5. Results before CI

Machine: 2 cores, loopback, 25 December 2026.

| | |
|---|---|
| Unit rows, both images | TP1 … TP7 ok; in two hours 28 new tunnels in time, never more than 4 there |
| Faults put into the code, one at a time, 8 (as before the patch; at 540 s; the count of tunnels not kept; the old one not given up; always the same routers; at every pass; exploratory tunnels too; those of one operation too) | each found by TP5, TP6 or TP7 |
| `hr1`, row 7, the same network twice side by side | with `0033`: a new LeaseSet at most 450 s after the one before (465 s in a third run), row OK. The fork without it: 581 s, so half a minute without one, row FAIL. The stock router beside them: 573 to 581 s |
| `p4-stand`: WP3, WP4 (the part that was red), WP5b, box, WP6, hidden; `e1`: case6, lsq1, nh1, e5, e6, e7, hr1 | passed |

## 6. A LeaseSet as soon as it can be (fork patch `0034`)

Found while the hidden router was made quicker; three waits without a reason, all
from i2pd:

| | Before | Now |
|---|---|---|
| A tunnel is still missing, nothing was sent | next attempt after 11.2 s | after 0.7 s, then twice as long each time, 11.2 s at most |
| No floodfill confirmed within 1.4 s and more | "will try again", but the 20 s between two publications held for it too | the next floodfill at once, three times; if it is our tunnels, not all of them get it |
| A second LeaseSet within those 20 s | 20 s from then on, and anew with each new tunnel | what is left of them |

| Row (`test-leaseset-publish`, both images) | |
|---|---|
| LP1 | attempts after 0, 0.7, 2.1, 4.9 s; the tunnel that comes is used by the next |
| LP2 | not confirmed: four floodfills within six seconds, then the interval |
| LP3 | asked for four times within the 20 s: published when the first ones are over |
| LP4 | all tunnels dropped, another network (`0035`): nothing is waited for (LP5: [network-changed.md](network-changed.md) §6) |

On loopback: the first LeaseSet of a hidden router's destination 3 to 4 s after its start,
before 13 to 37 s.

# Two routers end to end (Phase 4 WP6)

L1 (first expert), 2026-12-25. Plan: [p4-plan.md](p4-plan.md) WP6. Until now
every part had its own proof: the transport and the node over the stand's
routers, `inimd` with a router but without a network, `inimd` on the stand's
routers. Here the program runs as a person runs it: `inimd` with the router
it started itself, spoken to over its own socket.

| Patch | Where | What it is |
|---|---|---|
| **6a** | the fork stand, job `p4-stand`, part 3 | criteria: rows WE1 … WE13, WA1 … WA5 of [p4-test-matrix.md](p4-test-matrix.md) |
| **6b** | the real I2P network, workflow `real-net` | measurements: steps RN0 … RN12 (§4); no criterion of a patch depends on them but AC-P4-D07's (§5) |

Neither changes what `inimd` does. One option is new, for test networks only:
`--lane-keys N`, how many contacts a Destination takes before the node opens
another one (78 on the I2P network, where the option is refused).

## 1. The stand (6a)

`crates/inimd/tests/e2e_full.rs`, on a stand of its own (four routers, as
WP3's). Six people, one `inimd` each:

- **Alice** and **Bob** with routers of their own (`--router`,
  `--reseed-file` with the stand's bundle), so six routers in all;
- **Carol**, **Dave**, **Eve**, **Frank** attached to the stand's `srv` and
  `cli`: they are there for the public link.

What the node and the transport do was shown before, row by row, with the
router's own view of it (WP3's TS, WP4's SD and SB rows). These rows ask what
only the whole program can show: that the methods, the node, the transport,
the supervisor and the router are put together right, and that it goes on
when a piece is killed: the router (WE7), the program right after it said
"queued" (WE8), both at once as when the power goes (WE9), the program right
after the owner said yes to somebody who had been removed (WE11).

**What a refused person can find out.** Refused or blocked, the sender hears
nothing, and while one request is open INIM does not send another. A changed
client can: asked again, the owner's node acknowledges a refused person's
request and drops a blocked one's before the acknowledgement, which looks like
an owner who is away ([ADR-005](../adr/ADR-005-card-invitation-enrollment.md)).
WE4 and WE5 show both: `acknowledged` and `requested`. It is known and stays.

**The logs (WE13).** After the run every log is searched for what was said,
who the people are and what lets one in. The routers write at level debug
here, more than they ever do at home.

## 2. The audit (6a)

E-9 ([e9-traffic-audit.md](e9-traffic-audit.md)) read what a router asked of
the network, call by call. It left `inimd` for later. Alice's and Bob's
`inimd` now run under `strace` from their first call to their last, with all
their threads and every router they start; `crates/ci/wp6-audit.py` reads the
traces with E-9's parser and E-9's rules for a router, and has rules of its
own for `inimd`:

- no socket of any network family, not even one that fails; no `io_uring`,
  which would pass by the calls that are recorded;
- Unix sockets only: its own `inimd.sock`, its own router's `i2cp.sock` and
  `ctl.sock`;
- the one program it starts is its router.

And one order (WA5): on each I2CP connection a contact's address is looked up
before the first datagram goes out. A send on what a dead router knew would
show the contact's identity hash to a floodfill
([e7-results.md](e7-results.md), finding 3). For it `strace` records the
first five bytes of each write: of an I2CP frame, its length and its type.

Which program a line belongs to is followed through `clone`, `fork` and
`execve`; a call of a process nobody knows fails WA1.

**`strace` needs root.** `inimd` is not dumpable since
[ADR-015](../adr/ADR-015-agent-api.md): another process of the same user can
read neither its memory nor its descriptors, and `strace` is one. On the
runner it is `sudo strace -u <user>`; `inimd` itself runs as the user.

**`strace` and threads.** With its seccomp filter `strace` stops a process
only at the calls it records. That holds for a new thread only from its first
recorded call on: before it, `strace` stops the thread at **every** call. The
node's thread makes no network call, ever, so it stayed like that: SQLCipher
locks and unlocks memory some 130 000 times while it opens, and the node took
64 s to start instead of 2. `rseq` is the first call of every thread; with it
among the recorded ones the start takes 1.6 s.

What the audit does not show: SSU2 (off on the stand) and a reseed over
HTTPS. E-9's part B covers the regular image's cold start; nothing between
`inimd` and its router differs between the two networks.

## 3. What was found while it was built

- **Two minutes for a yes that was cut off (WE11).** When the owner's program
  stops right after the yes, the enrollment is finished two to four minutes
  after its next start. The claimant's router still has its session with the
  owner's *enrollment* Destination and sends the acknowledgement on it, where
  the owner's new router cannot open it; i2pd takes a new session from the
  same peer only when the old one is 120 s old. For lanes `HELLO` settles
  this at once (WP4 patch D3); the enrollment Destination has no `HELLO`.
  Nothing is lost, it comes late. Left as it is; whether it is worth a
  `HELLO` there is a question for the numbers of the real network (RN2, RN7).
- In the tools: the `strace` behaviour above, and the word `p4:not_run` in
  `STATUS.md` since the stand runs in parts (the job that writes the line was
  not told how the parts ended; `result.txt` was right).

## 4. The real network (6b)

`crates/inimd/tests/real_net.rs`, run by `crates/ci/real-net.sh` in the
workflow `real-net`: Alice and Bob with routers of their own (the regular
image, first peers from I2P's reseed servers), Carol attached to Bob's.

| Step | What is measured | Question of the plan (§7) |
|---|---|---|
| RN1 | from nothing to a LeaseSet the router has verified | first start |
| RN2 | from the import of an invitation to `established`, to the conversation, to the rotated key | numbers for the UI |
| RN3 | records of an earlier run: what is left a day later | D11: how many are lost in a day |
| RN4, RN11 | 18 records dated one, three and seven days ahead: read after a minute and after an hour | D11: how many floodfills keep them |
| RN5 | 8 records each of 82 and of 16 entries, on i2pd's and on Java's floodfills: found, and how long it took; the same for keys nobody used | D5: is one bucket of 82 worth it |
| RN6 | texts each way: times, lost, twice | numbers for the UI |
| RN7 | a public link: the request, the owner's yes, the conversation | numbers for the UI |
| RN8 | a person found by npub alone | D11 |
| RN9 | a text each way every 20 s from 23:50 to 00:20 UTC | C-5: the daily window |
| RN10 | a revocation until `router_confirmed` | §7.9 B |
| RN13 (since F-14) | how many routers each router knows after 5, 30 and 60 minutes; to how many different ones it was connected in the first hour; of those it came to know, how many cannot be reached and relay nothing; since fork patch `0035` also how many first routers a hidden router took and gave up, and how many tunnels they declined of those built | F-14, ADR-024 |
| RN14 (since fork patch `0035`) | the way to each contact as the node measures it (P5.3, `info.node.ways`): half and 95 of 100 round trips within, the longest, datagrams lost and sent again | the waits of P5.3 on the real network |
| RN15 (since Phase 6 patch P6.6) | two agents with profiles of their own, at Alice's router and at Bob's: the program of the guide and `inim-mcp`, a question every five minutes from RN2 to the end: how long an answer took, how many were lost, how many came twice | [p6-test-matrix.md](p6-test-matrix.md), P6.6 |

Two jobs side by side since F-14: `real-net`, and `real-net-hidden` with both
routers hidden, which leaves out what it has no part in (RN3, RN4, RN5, the
records of RN11).

RN5 compares records, not lanes: a lane is always 82 entries, and the network
sees only the length (3 991 bytes against 1 351, five tunnel messages against
two).

**A runner is not a home.** It is behind NAT, new to the network at every
run, and gone after hours. So the numbers are those of a phone that has just
installed INIM, not of a desktop that has run for a week: the worst of the
usual cases. Both routers have one address, which I2P does not put into one
tunnel; that costs nothing here.

**Other people's data.** A router's log names other routers and their
addresses. It never leaves the runner: `log-words.py` writes it anew from the
words the router's own source holds, with counts, and the log is deleted. The
record is searched for addresses and router names before it is published, and
is not published if one is found. The routers take no transit tunnels: a CI
runner is no place for other people's traffic.

**When it runs.** At a push of a branch `l3/net*` (for F-14 `l3/f14*`, before it `l3/p4-wp6*`), by hand, and every
evening at 20:17 UTC so that it covers midnight. Every run costs about two
hours of one runner, in the evening four. The record:
`runs/<sha>/real-net/<run id>-<attempt>/`.

## 5. What closes with it

- **AC-P4-D07** (two real routers end to end): 6a's rows, and a run of
  `real-net` in which two people met by invitation (RN2 `ok`) and every text
  each way arrived once (RN6 `ok`).
- The rest of §4 is numbers: for the UI and the user documentation, and for
  the owner where the plan left him a decision (D5).
- **AC-T-11** (restart of router and core) and **AC-MVP-07** (the product's
  traffic audit) belong to P5.6 of [p5-plan.md](p5-plan.md), which runs this
  part (`P4_PARTS="wp6"`) for them.

# E-9 — results

Design [`e9-traffic-audit.md`](e9-traffic-audit.md), criteria
[`e9-test-matrix.md`](e9-test-matrix.md) (fixed before the first CI run).
Register AC-P1-E09.

**Status: COMPLETE** — verified by CI run of record
[49882418809](https://github.com/kidulinim/inim/actions/runs/49882418809)
(commit `01eec66` in `main`): part A in part 5, every row OK; part B in the
build job, 7 of 7 checks. No router change.

## Answer

The fork originates router links and reseed, and nothing else. In operation
(part A) every network call of the two fork routers went to another router's
published NTCP2 address, its own listener, its own I2CP or control socket,
or the kernel (netlink); INIM's data travelled through stock i2pd routers of
two releases, and the floodfills received no LeaseSet but INIM's Encrypted
LS2. With its default configuration and no peers (part B) the router resolved
only its 15 reseed hosts and connected only to them, on their URL ports: no
NTP, no UPnP, no IPv6, no other name, nothing else.

## Part A — stand mode `e9`, local, fork `0001–0021`

One local run on 2026-12-16 (`e9-20261216T164959Z`, 16:49–16:53 UTC, about 3
minutes with the stand start; two cores, test-hook build). ff1: stock i2pd
2.61.0 built from the pinned base without a patch; ff2: stock i2pd 3.0.0.1
(commit `56958857`, reports 3.0.0). Every row OK; V7 ok; secret scan clean.

| Row | Result |
|---|---|
| 0 | ff1 stock 2.61.0, ff2 stock 3.0.0, srv and cli the fork (same binary); no test hooks |
| A1 | S's and C's Encrypted LS2 accepted (F-12) and stored on both stock floodfills; S's publication verified by a stock floodfill's answer; allowlists on, 1 key each |
| A2 | srv and cli each logged 2 explicit-peer lines (S's and C's inbound and outbound pools through ff1, ff2); transit tunnels at ff1 40, ff2 39; both stock routers hold srv's and cli's RouterInfo |
| A3 | S and C resolve each other's b33 (answered by the stock floodfills); datagrams 20 of 20 each way |
| A4 | srv: 252 calls, cli: 195 — the NTCP2 listener (bind and listen at each of the two starts: 4), outbound links 1 each, inbound links 1 each, link sends 147 / 95, own I2CP and control socket calls 83 / 78; **violations 0** |
| A5 | the floodfills received 4 LeaseSet stores, all type 5 for S's or C's store hash; no other local destination on srv or cli; no reseed download |
| A6 | (recorded) the stock routers under the same stand config: ff1 442 calls, ff2 407, violations 0 each |

## Part B — cold start, local

`e9-coldstart.py` in a new network and mount namespace (root), on the
test-hook binary (CI runs it on the regular one): every check passed.

| Row | Result |
|---|---|
| B1 | only `lo`; 192.0.2.1 unreachable |
| B2 | the router reseeded in vain (7 `Failed to reseed from servers` lines) and opened I2CP after 181 s, when its reseed gave up (180 s, `RESEED_GIVEUP_TIMEOUT`) |
| B6 | default `reseed.urls`: 15 HTTPS URLs, 15 hosts |
| B3 | 15 names resolved, 140 questions (A and AAAA): all of them reseed hosts |
| B4 | 70 TCP connects, each to a reseed host's address on its URL's port (443, or 8443) |
| B5 | no other address: 140 DNS sends to the namespace's resolver; 370 network calls, the rest sockets, its two listening ports (NTCP2, SSU2: bound, nothing sent), its own two Unix sockets and the C library's probe of nscd (absent) before DNS |

## CI

**Run of record 49882418809** on `01eec66` (in `main`), 2026-12-16.

- **Part A** (part 5, 9 minutes with both stock builds): every row OK, V7 ok,
  secret scan clean, V8 markers present
  (`runs/01eec66…/e1/49882418809-1/e9-20261216T194446Z`). ff1 stock 2.61.0
  (sha256 `107ad4cc0bd52632…`), ff2 stock 3.0.0.1 reporting 3.0.0
  (`633da3168cf2b77c…`), srv and cli the fork (`ffed4a018876049a…`). A1: S's
  and C's Encrypted LS2 stored on both stock floodfills, S's publication
  verified; A2: both owners' tunnels only through the stock routers, transit
  tunnels ff1 37, ff2 41; A3: datagrams 20 of 20 each way; A4: srv 246
  calls, cli 216 — links to stand routers, own listener, own I2CP and
  control sockets — **violations 0**; A5: 4 LeaseSet stores, all type 5 for
  S or C, no other local destination, no reseed download; A6 (recorded):
  ff1 394 calls, ff2 355, violations 0.
- **Part B** (build job, regular image): 7 of 7 checks — I2CP after 181 s,
  15 reseed names (140 questions), 70 connects to reseed hosts on their URL
  ports, 370 network calls, nothing else.
- **Trace lines and calls.** `e9_router` prints the trace's lines, `e9_net`
  the calls (srv 264 and 246, cli 227 and 216, ff2 357 and 355). The
  difference is strace's split lines: a call interrupted by another thread is
  written as `<unfinished ...>` and `<... resumed>` and counted once. In the
  four local traces every line is accounted for this way (srv 256 lines = 248
  calls + 4 split pairs). The CI traces are not kept in the evidence, so the
  next stand patch copies them there, and `e9-audit.py` reports the line
  accounting and classifies a call that is never resumed (cut off when the
  process ends) by its arguments instead of dropping it (finding 3).
- Other modes of the run: all passed; `lsq1` passed on retry
  (`failed-lsq1-20261216T202210Z/`, rows 1–2): a finding, see
  [e7-results.md](e7-results.md) "CI" and the audit log.

Earlier: run 49859543370 on `fa2ab34` was red, and not a run of the criteria
for part A: part 5 stopped in the stock build (i2pd 3.0.x links Boost.JSON
and Boost.URL, `Makefile.linux`: `-lboost_json -lboost_url`, which the job
did not install). The step now installs `libboost-json-dev` and
`libboost-url-dev`; the criteria are unchanged. Part B passed in that run
too.

## Findings

1. **Interop holds both ways.** Stock floodfills of the pinned base and of
   the latest upstream release store, flood and answer INIM's Encrypted LS2,
   carry INIM's tunnels and accept the fork's RouterInfos; the fork routers
   accept theirs. Nothing in this exchange told the stock routers apart from the fork.
2. **Only reseed reaches outside before the first peer.** The reseed list is
   the only source of names; SSU2 binds its port and sends nothing without
   peers; NTP stays off (`nettime.enabled` default false). The reseed
   servers are clearnet hosts that see the router's address — the expected
   "reseed" of §15.1; INIM's own reseed choice (bundled file, own servers)
   is Phase 4's (onboarding, §10.1).
3. **The audit drops a call that strace never finished** (`e9-audit.py`
   `parse`: an `<unfinished ...>` line with no `<... resumed>`, as when a
   router ends during a call). None was seen locally, and the routers stop
   by SIGTERM. Fixed in the stand patch of 2026-12-17: such a call is
   audited by its arguments (result `?`), a resumed line of another call no
   longer drops the pending one, `e9_lines <router>` prints the accounting,
   and the four traces go to the run directory (about 220 KB; `-s 0`, no
   payload). Local run `e9-20261217T053510Z`: every row OK; srv 226 lines =
   221 calls + 5 split pairs, cli 226 = 224 + 2, ff1 417 = 417, ff2 383 =
   383; nothing unresumed or skipped; violations 0. The cold start with the
   new parser: 7 of 7, 370 calls, as in CI. Selftest T177 and two
   `e9-audit.py` self-checks cover it. Verified by CI run of record
   [49987462847](https://github.com/kidulinim/inim/actions/runs/49987462847) (commit `029c8b1`):
   part A every row OK, violations 0; the four traces are in the evidence
   (218 KB); srv 255 lines = 237 calls + 18 split pairs, cli 225 = 219 + 6,
   ff1 401, ff2 387; nothing unresumed or skipped at any router. The 18
   lines of srv in run 49882418809 (264 − 246) fit the same explanation.
   Part B 7 of 7.

## Not covered

As the design §5: `inimd` (Phase 4: the same audit with the core in front),
SSU2 in operation, a successful HTTPS reseed and the real network, Java I2P
routers.

## Evidence

- CI run of record 49882418809 on `01eec66`: part A
  `runs/01eec66…/e1/49882418809-1/e9-20261216T194446Z/` (`e9.txt`, router
  logs; the traces were not kept — finding 3); part B in
  `runs/01eec66…/build.log`.
- Earlier CI run 49859543370 on `fa2ab34`: part B passed; part A did not run.
- Local: part A `e9-20261216T164959Z`, and after finding 3's fix
  `e9-20261217T053510Z` (traces in the run directory); part B the cold-start
  output above.

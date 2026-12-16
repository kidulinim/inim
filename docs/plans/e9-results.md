# E-9 — results

Design [`e9-traffic-audit.md`](e9-traffic-audit.md), criteria
[`e9-test-matrix.md`](e9-test-matrix.md) (fixed before the first CI run).
Register AC-P1-E09.

**Status: IMPLEMENTED — VERIFICATION PENDING** (CI run of record to come).
Locally every row of both parts passes on fork `0001–0021`. No router change.
In CI part B has passed; part A has not run yet (below, "CI").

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

- **Run 49859543370** on `fa2ab34` (in `main`), 2026-12-16: red, and not a
  run of the criteria for part A. Part 5 stopped in its first own step, the
  stock build: i2pd 3.0.x links Boost.JSON and Boost.URL (`Makefile.linux`:
  `-lboost_json -lboost_url`), whose libraries the job did not install
  (their headers come with `libboost-dev`, so it compiled and failed at the
  link). The local runs had them installed. `e9` did not start; the
  criteria are unchanged. The step now installs `libboost-json-dev` and
  `libboost-url-dev`; the step, run as CI runs it, builds both releases
  (2.61.0, 3.0.0.1 reporting 3.0.0).
- Part B passed in the same run's build job on the regular image: the same
  7 checks as locally, I2CP after 181 s, 15 names (140 questions), 70
  connects to reseed hosts on their URL ports, 370 network calls, nothing
  else.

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

## Not covered

As the design §5: `inimd` (Phase 4: the same audit with the core in front),
SSU2 in operation, a successful HTTPS reseed and the real network, Java I2P
routers.

## Evidence

- Local: part A `e9-20261216T164959Z`; part B the cold-start output above.
- CI: part B passed in run 49859543370 (`runs/fa2ab34…/build.log`); part A
  to come (part 5 of the `e1` job).

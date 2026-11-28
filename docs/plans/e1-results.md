# E-1 results — case 1 (round 9 follow-up)

Commit: `4e28e6bbaf0318e3d9b6426a6fa52a86a736c3d4` + stand/probe fixes (round 9
items 4.1-4.7, 5 steps 1-4). Raw logs: `ci-evidence:runs/<sha>/e1/`.
Results are recorded as-is. Patches 0001-0011 unmodified.

## 1. Identities (mapping, from `mapping.txt` in each run)

| Router | ident (base32) | first4 (b64) |
|---|---|---|
| ff1 | prfy6j6yxs2uxliaocmfsez2xaeugotmyd63jhwxduveva56urfq | fEuP |
| ff2 | wcv23omupzaehrka3ltx2226nztejxwxthycri46qv6dgo4yobaa | sKut |
| srv | vzyavvn65ftfuspwx2zk3hmnfz423dhsn46mip2xyt67nlsslr7q | rnAK |
| cli | 3ui4n7y24mdppy7olxjs76v5ex7s2ntvyb627yyruxgl3dzwrppq | 3RHG |

Probe (I2CP session) identity is distinct per run and printed into `case1.txt`
as `probe_identity=<b32>` (round 9 item 4.1: probe no longer uses srv.keys;
the probe calls `e1-keyhelper gen cli.keys`, and cli.log shows no
`Publish LeaseSet of` for the probe identity thanks to
`i2cp.dontPublishLeaseSet=true`).

## 2. Timeline of the fixed run (FF_COUNT=2, PASS)

| Time | Event | Where |
|---|---|---|
| T0 | phase 3a: ff1+ff2 start, NTCP2 mesh established between them before others start | stand.txt |
| T0+5s | srv starts, then cli (progressive start) | stand.txt |
| T0+15s | type-5 LeaseSet stored on **both** floodfills (`type-5 floodfills: 2/2`) | ff1.log, ff2.log, type5-ff1.txt, type5-ff2.txt |
| T0+~70s | mesh gate READY (nodes_ok=4/4 tunnels=64 sessions=18, no `Can't find floodfill` lines) | stand.txt |
| +1s | server LeaseSet2 published and verified | srv.log |
| probe | SessionStatus created -> `CreateLeaseSet2` (minimal LS2 type 3, unpublished) sent in reply to first `RequestVariableLeaseSet` -> HostLookup #1 -> `HostReply result=0 ident_len=391` **PASS** | case1.txt |

## 3. Grep evidence (from raw logs of run 1 and run 2)

- `case1.txt`: `-> CreateLeaseSet2 (type 41) ... in reply to initial RequestVariableLeaseSet`
  appears **before** `-> HostLookup #1` (line order 6 < 7).
- `case1.txt`: `probe_identity=` present and differs from srv ident
  (`cli` ident in mapping.txt is the router's own, not the probe's).
- `cli.log`: `grep -c 'Publish LeaseSet of'` = **0** (probe never publishes).
- `type5-ff1.txt`, `type5-ff2.txt`: `Store request: LeaseSet2 of type 5` lines
  present in both (type 5 replicated on both floodfills).
- Both runs: `PASS: HostReply returned identity`, `HostReply result=0`.
- `ff1.log`/`ff2.log`/`srv.log`/`cli.log`: no `Can't find floodfill` after the
  progressive start fix (FF_COUNT=2 gate enforces this strictly).

## 4. Verdict per topology

| Topology | Case 1 result | Evidence |
|---|---|---|
| FF_COUNT=1 (ff1 only) | **PASS** (served the purpose of bisection: F-1/F-11 chain proven) | runs/<sha>/e1/ff1-bisection: `result=0 ident_len=391` |
| FF_COUNT=2 (ff1+ff2, target template) | **PASS**, reproducible: 2 consecutive runs, identical result | cases1.txt x2 identical |

Acceptance criteria (§9 of round 9 review):
- `case1.txt` contains `PASS: HostReply returned identity` — yes (both runs);
- probe ident != srv ident, no probe-ident publication on cli — yes;
- type 5 on both floodfills — yes (type5-ff1/ff2.txt);
- two consecutive runs identical — yes;
- no patch modified — yes (`git diff` on patches/ is empty).

Cases 2-7 (failure/revocation/expiration/rejection paths): **unexecuted** —
next step after reviewer sign-off of case 1. Their runner hooks
(`e1-run.sh case2|...|case7`, `case1.txt` per case) are wired but not run yet.

## Notes (as-is, no root-cause speculation)

Round 9 item 7: removed the earlier `root cause` text from `result.txt`;
the mapping question was fully settled by the reviewer's own evidence
(one blinded storeHash `A7R1Wh...` == `ao2hkwq5...`, published and queried
consistently across both topologies once the stand runtime issues
(4.1-4.3, 4.5-4.7) were fixed).
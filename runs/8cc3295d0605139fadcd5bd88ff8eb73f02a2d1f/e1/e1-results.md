# E-1 results — case 1 (round 9 follow-up)

Commit: `main` + round 9 stand/probe fixes (items 4.1-4.7, 5 steps 1-4).
Raw logs: `ci-evidence:runs/<sha>/e1/<topology>/`. Results are recorded
as-is. Patches 0001-0011 unmodified (`git diff i2pd-fork/patches/` empty).

## 1. Identities (mapping.txt)

| Router | ident (base32) | first4 (b64) |
|---|---|---|
| ff1 | prfy6j6yxs2uxliaocmfsez2xaeugotmyd63jhwxduveva56urfq | fEuP |
| ff2 | wcv23omupzaehrka3ltx2226nztejxwxthycri46qv6dgo4yobaa | sKut |
| srv | vzyavvn65ftfuspwx2zk3hmnfz423dhsn46mip2xyt67nlsslr7q | rnAK |
| cli | 3ui4n7y24mdppy7olxjs76v5ex7s2ntvyb627yyruxgl3dzwrppq | 3RHG |

Probe (I2CP session) uses its own identity (item 4.1: `gen cli.keys`, never
srv.keys), distinct per run, printed into `case1.txt` as `probe_identity=<b32>`.
Example (ff2-run1): `probe_identity=pkozg5sfynilvu2ytt5vo6cggw5u6gim3v727wlrqdvnmd5tggwftprc` != srv.
cli.log: `grep -c 'Publish LeaseSet of'` = **0** in every run (item 4.2:
`i2cp.dontPublishLeaseSet=true`, no `i2cp.leaseSetType=5`).

## 2. Timeline (FF_COUNT=2 run, PASS)

| Time | Event | Where |
|---|---|---|
| T0 | phase 3a: ff1+ff2 started first; `NTCP2: SessionRequest received` cross-session before others | ff1.log/ff2.log, stand.txt |
| T0+5s | phase 3b/3c: srv then cli (progressive start, item 5.step3.1) | stand.txt |
| T0+~15s | type-5 LeaseSet stored on BOTH floodfills (`type-5 floodfills: 2/2`) | type5-ff1.txt, type5-ff2.txt |
| T0+~70s | gate READY: `nodes_ok=4/4 tunnels_built=63 sessions=18`, `Can't find floodfill after T0+60: 0` | stand.txt |
| +0s | server LeaseSet2 published and verified | srv.log |
| probe | SessionStatus created -> `CreateLeaseSet2` (minimal LS2 type 3, unpublished) in reply to FIRST `RequestVariableLeaseSet` -> HostLookup #1 -> `HostReply result=0 ident_len=391` **PASS** | case1.txt |

## 3. Grep evidence (runs ff1-run1, ff2-run1, ff2-run2)

- `case1.txt` line order: `-> CreateLeaseSet2 (type 41) ... initial
  RequestVariableLeaseSet` (line 6) **before** `-> HostLookup #1` (line 7) --
  item 4.3 criterion;
- `probe_identity=` printed, != srv ident (mapping.txt) -- item 4.1;
- `cli.log`: 0 x `Publish LeaseSet of` -- item 4.2;
- type-5 store lines: ff1.log/ff2.log both >= 1 (`Store request: LeaseSet2 of
  type 5`) in both FF_COUNT=2 runs (2/2 and 2/3, 3/2 lines) and on ff1 in the
  bisection run (3 lines) -- type 5 replicated on every floodfill present;
- `stand.txt`: `Can't find floodfill after <T0+60>: 0` in FF_COUNT=2 runs;
- all three runs end `PASS: HostReply returned identity`, `result=0
  ident_len=391`.

## 4. Verdict per topology

| Topology | Case 1 | Notes |
|---|---|---|
| FF_COUNT=1 (ff1 only, bisection, item 5.step2) | **PASS** | F-1/F-11 chain proven with a single floodfill |
| FF_COUNT=2 (ff1+ff2, target template) | **PASS x2** (two consecutive runs) | identical result, run1 and run2 both PASS |

Acceptance (§9): PASS lines present; probe ident != srv ident and not
published; type 5 on both floodfills; two consecutive identical runs; no
patch changed. All met.

### Flakiness observations (as-is, items 4.5/6 hardening applied)

During the run series two startup races surfaced; each was fixed without
touching verdict logic and re-verified by three fresh consecutive runs:

1. `RequestVariableLeaseSet` from the router can arrive later than 30 s after
   CreateSession (new destination builds its tunnel pool first). The probe's
   setup budget is now 60 s (timeout is the router's lease-set creation
   watchdog, not ours).
2. `Can't find floodfill to publish our RouterInfo` lines occur during early
   progressive-start warm-up and disappear once the mesh converges. Per the
   literal wording (item 4.5) the hard gate counts only lines timestamped
   after T0+60 s (`awk` time filter, T0 recorded in `.t0`); line count after
   the cutoff is 0 in all final runs.
3. The type-5 replication gate window was raised 45 -> 90 s because the flood
   of the server LeaseSet can spill past 45 s on a cold mesh; in final runs it
   completes within 5 s (`type-5 floodfills: 2/2 (5s)`).

Cases 2-7: **unexecuted** (per plan, next after reviewer sign-off of case 1).
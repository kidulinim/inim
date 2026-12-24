# E-9 test matrix — traffic audit, stand mode `e9` (part A) and the cold start (part B)

Criteria are fixed before the first CI run and not revised after it without an
owner decision (same rule as E-1…E-10, Appendix B). Written on 2026-12-16
together with the code that checks them.

- **Spec:** v0.12 Appendix C E-9 ("Traffic audit — Only router links, reseed,
  INIM data"); §7.8; §15.1 "Traffic audit"; §15.3 item 7. Owner, 2026-12-07:
  interop with stock i2pd routers. Register: AC-P1-E09.
- **Design:** [`e9-traffic-audit.md`](e9-traffic-audit.md). **Results:**
  [`e9-results.md`](e9-results.md).
- **Lane:** L2; no fork patch.

## Part A — stand mode `e9` (`e1-run.sh e9`, part 5)

Every row prints `OK(e9): <row>:` or `FAIL(e9): <row>:`; a FAIL row fails the
mode. The rows are decided by `i2pd-fork/scripts/e9-verdict.py` from the
probe's facts (`e9_*` lines of `e9.txt`), the audit's classes (`e9_router`,
`e9_net` lines, `e9-audit.py` over each router's strace of the whole run,
written after the stand stopped), the routers' logs and srv's and cli's
configs; a missing fact is a FAIL. ff1 runs stock i2pd 2.61.0 (until
2026-12-24 the pinned base, no patch), ff2 stock i2pd 3.0.0.1; srv and cli run
the fork.

| Row | Claim | Criterion |
|---|---|---|
| 0 | — | ff1 is stock i2pd 2.61.0 and ff2 stock i2pd 3.0.0 (`--version`; no "INIM fork" string in the binary), srv and cli the fork; no test hooks configured (no `inim.test.*` in srv's or cli's `i2pd.conf`) |
| A1 | interop | S (srv) and C (cli) created, their Encrypted LS2 accepted (F-12), each stored on **both** stock floodfills (`Store request: LeaseSet2 of type 5 for <store hash>` in ff1's and ff2's log); S's publication verified (`leaseset_verified`, its lookup answered by a stock floodfill); both allowlists on with 1 key |
| A2 | interop | S's and C's tunnels run only through the stock routers: srv's and cli's logs each have at least 2 `tunnel length has been adjusted to 2 for explicit peers` lines (inbound and outbound pools with `explicitPeers` = ff1, ff2); each stock log has at least one transit tunnel created; each stock router holds srv's and cli's RouterInfo |
| A3 | interop, INIM data | With the key rings set, S resolves C's b33 to C's identity and C resolves S's (`result=0`, lookups answered by the stock floodfills); of 20 datagrams each way at least 18 arrive |
| A4 | router links only | srv and cli, over the whole run (stand start, reseed from the local zip, both owners, the datagrams, stop): at least one call; **no violation** — every `connect` and every addressed send goes to another stand router's NTCP2 address (127.0.0.1, ports 20111–20114 but its own), every send on a connected socket is on such a link or on an inbound link to its own NTCP2 port, every `bind` / `listen` is its own NTCP2 port or its own I2CP / control socket, every accepted connection is on those, the rest is netlink; at least one outbound link, one listener, one link send and one own Unix socket |
| A5 | no public LeaseSet, no other destination | The two floodfills' logs together have at least one LeaseSet store request, and every one is `LeaseSet2 of type 5` for S's or C's store hash (no type 1, 3 or 7, no other store hash); srv's and cli's logs have no `Clients: Local address` / `Clients: Local destination` line (no destination but INIM's sessions) and no `Reseed: Downloading` line |
| A6 | — | Recorded, not a criterion: the stock routers' audit classes (they ran the same stand config) |

V7 (srv's store hash: S's first accept line) and the secret scan run as for
every mode; V8 requires `OK(V7)`, `OK(e9): 0:`, `OK(e9): A1:` … `OK(e9): A6:`
and `DONE (e9: facts recorded`.

**Measured, not criteria:** the number of calls per router and class; the
datagrams delivered of 20; the transit tunnels at each stock router.

## Part B — cold start (`e9-coldstart.py`, build job, regular image)

`sudo unshare --net --mount -- python3 -I e9-coldstart.py --i2pd ./i2pd --build
regular`; V2 requires `e9-coldstart (regular): all checks passed`. The
router: an empty data dir, its default configuration except `loglevel = info`,
`i2cp.enabled = true` and the I2CP and control socket paths; the namespace's
resolver on 127.0.0.1:53 answers A queries with addresses of its own from
198.18.0.0/15 and records each name.

| Row | Claim | Criterion |
|---|---|---|
| B1 | — | The namespace has only the interface `lo`; a TCP connect to 192.0.2.1 fails with "network unreachable" |
| B2 | — | The router ran, logged `Reseed: Failed to reseed from servers` (it tried) and its I2CP socket answered within 330 s |
| B6 | reseed | `i2pd --help` of the same binary lists the default `reseed.urls`: at least 5 HTTPS URLs, one host each |
| B3 | reseed only | At least one name was resolved, and every name the router asked for is the host of one of those URLs |
| B4 | reseed only | At least one TCP connect, and every TCP connect went to an address the resolver gave for a reseed host, on that host's URL port (443, or 8443 for one host) |
| B5 | nothing else | No other address in any call: the only UDP sends are DNS queries to 127.0.0.1:53, no IPv6 address, no Unix socket but the router's own two; binds of its own listening ports are not traffic |

## Changes before the first CI run

None.

## Run-level

- The CI run of record has `e9` alone in part 5 (new) with both stock
  routers built, every mode of every part green, and the build job's V2 with
  the cold-start marker; build V1–V6 with 21 patches (no patch added).
- Every other mode passes unchanged (`E1_STRACE_DIR` and `I2PD_<router>` are
  set only for `e9`).

**Met** by the CI run of record
[49882418809](https://github.com/kidulinim/inim/actions/runs/49882418809)
(commit `01eec66` in `main`): `e9` alone in part 5 with both stock routers
built, every row OK; the build job's V2 with
`e9-coldstart (regular): all checks passed (7 checks)`; every mode of every
part green (`lsq1` in part 2 on retry, a finding of its own:
[e7-results.md](e7-results.md) "CI"); build V1–V6 with 21 patches. The first
CI run (49859543370) stopped before `e9` at the stock build, an
infrastructure failure fixed in the workflow; the criteria are unchanged.

## After the run of record

- 2026-12-17 (finding 3 of [e9-results.md](e9-results.md)): a call strace
  never finished (`<unfinished ...>` with no `<... resumed>`) is audited by
  its arguments instead of dropped; `e9_lines <router>` prints the line
  accounting (lines = calls + split pairs + skipped lines); the four traces
  are copied to the run directory and so to the evidence. Rows A1–A6 and
  B1–B6 are unchanged.
- Verified by CI run of record [49987462847](https://github.com/kidulinim/inim/actions/runs/49987462847)
  (commit `029c8b1`): every row OK; `e9_lines` for all four routers
  (unresumed 0, skipped 0), the four traces in the evidence.

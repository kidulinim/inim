# E-7 test matrix — restart persistence, stand mode `e7`

Criteria are fixed before the first CI run and not revised after it without an
owner decision (same rule as E-1…E-10, Appendix B). Written on 2026-12-16
together with the code that checks them.

- **Spec:** v0.12 Appendix C E-7 ("Router/core restart persistence of
  Destination + authorization — No key regeneration"); §9.3, §10.1; §15.1
  "i2pd restart / core restart" (router part); §15.3 items 5 and 6. Register:
  AC-P1-E07.
- **Design:** [`e7-restart.md`](e7-restart.md) (claims K1–K4, the router's
  code, the phases). **Results:** [`e7-results.md`](e7-results.md).
- **Lane:** L2 stand mode `e7`; no fork patch.

## Stand rows (`e1-run.sh e7`)

Every row prints `OK(e7): <row>:` or `FAIL(e7): <row>:`; a FAIL row fails the
mode. The rows are decided by `i2pd-fork/scripts/e7-verdict.py` from the
probe's facts (`e7_*` lines of `e7.txt`); a missing fact is a FAIL. The five
phases are `core` (S's core crashes, srv runs on), `term` (srv SIGTERM), `kill`
(srv SIGKILL), `cli` (cli SIGTERM) and `reset` (srv SIGTERM, its data dir
deleted); `t_r` is the moment a phase's restart began. "Restarted owners":
S in `core`, `term`, `kill` and `reset`; C1 and C2 in `cli`.

| Row | Claim | Criterion |
|---|---|---|
| 0 | — | No test hooks configured (no `inim.test.*` in srv's or cli's `i2pd.conf`) |
| C0 | — | S, C1, C2 created at the first attempt, their Encrypted LS2 accepted (F-12) and on both floodfills; `status` shows the allowlists from the session options (S: on, 2 keys; C1, C2: on, 1 key); `keyring.set` both ways and `subscribe` `ok`; baseline: C1 and C2 resolve S's b33 to S's identity and S resolves theirs; each ping reaches S and S's pong reaches C1 and C2 (one retry each) |
| 1 | K3 | Step 1: `allowlist.remove` [C1's key] → `ok`, `allowed=1`, `revoked=1` |
| 2 | K1, K4 | `core`: srv's control channel answers `unknown_dest` for S at most 5 s after the probe closed S's connections. `term`, `kill`, `cli`, `reset`: `e1-stand.sh halt` stopped the router (SIGTERM within 30 s), `relaunch` started it, its I2CP socket answered within 60 s. In every phase every restarted owner is created again at the **first** attempt (`SessionStatus` created) |
| 3 | K1 | In every phase every restarted owner's LeaseSet is accepted (F-12 accept line with its store hash, i.e. the same Destination on the same day) after `t_r` and reaches both floodfills after `t_r`; S's gets `leaseset_verified`; the restarted side's lookup of its peer after the key ring returns the peer's identity, and C1's fresh lookup of S returns S's identity |
| 4 | K1, K2 | After each router stop (`term`, `kill`, `cli`, `reset`), before the relaunch, that router's data dir holds files, but none under `destinations/` or `tags/`, and no file contains any of the 12 Destination secrets. After `term`, `kill` and `cli` the router's own key files (`router.keys`, `ntcp2.keys`) are unchanged; after `reset` srv has a new `router.keys` |
| 5 | K3 | In every phase, right after creation and before any control request, each restarted owner's `status` shows its allowlist on with exactly the core's keys (S: 1, C2's; C1, C2: 1, S's); the restarted side's lookup of its peer (S → C2, or C2 → S in `cli`) fails (`result` ≠ 0) with `F-1: no key ring entry` in that router's log until the probe gives the key ring again, and gets `result=0` after it |
| 6 | K3 | The revoked contact stays refused: in every phase C1 (S's LeaseSet still lists it) resolves S (`result=0`) and sends at least 10 datagrams; none of C1's datagrams sent after step 1 reaches S in any phase; S's `status` has `drops.not_allowlisted` ≥ 1 in every phase |
| 7 | K2 | No LeaseSet key changed: in every phase S's datagrams reach C2, whose allowlist holds only S's static key from before the restarts, and C2's reach S under S's allowlist; C2's `drops.not_allowlisted` is 0 |
| 8 | K4 | In every phase datagrams flowed both ways in the 20 s before the restart (C2 → S and S → C2, ≥ 1 each), and both directions deliver again within **180 s** of `t_r` |

**Measured, not criteria** (printed as facts, written into the results): the
time to `unknown_dest` after the core's crash; each router's stop time
(`stop_ms`); the time until the relaunched router's I2CP socket answers; from
`t_r` to the first datagram delivered C2 → S and S → C2 in each phase; the
data dir's file count; S's `not_allowlisted` count per phase.

V7 (srv's store hash: S's first accept line) and the secret scan run as for
every mode; V8 requires `OK(V7)`, `OK(e7): 0:`, `OK(e7): C0:`, `OK(e7): 1:` …
`OK(e7): 8:` and `DONE (e7: facts recorded`.

## Why 180 s (row 8)

From the code (design §2): every phase starts when the sessions are older
than 120 s, so the restarted side's first New Session replaces the old one at
once; delivery then waits for the restarted side's tunnels, LeaseSet, key
ring and lookup. Local runs measured 10–79 s ([results](e7-results.md)).
180 s is more than twice the slowest local phase and well under the
10-minute lease lifetime that would mean the restarted side's New Session
never arrived.

## Changes before the first CI run

From the local runs of 2026-12-16 (results, findings 1–3); the criteria's
text is unchanged.

- After run 1: phase `reset` added (rows 2–8 name it; row 4: new router keys
  after it). The owners' tunnels got two hops. A session that a restart ended
  sends again only after it resolved its peer (it used to send at once and
  made the router look up the peer's plain identity hash, finding 3).
- After run 2: every owner's tunnels go through the two floodfills only
  (`explicitPeers`); in run 2 the reset phase's delivery failed because cli
  kept building through srv's old identity (finding 2), and in run 1 the
  `cli` phase because srv had marked cli unreachable (finding 1).

## Run-level

- The CI run of record has `e7` in part 4 after `e5`, and every mode of every
  part green; build V1–V6 with 21 patches (no patch added).
- `e1-stand.sh` (`halt`, `relaunch`, `I2PD_<router>`, `E1_STRACE_DIR`) changes
  nothing for the other modes: every other mode passes unchanged.

**Met** by the CI run of record
[49882418809](https://github.com/kidulinim/inim/actions/runs/49882418809)
(commit `01eec66` in `main`): `e7` in part 4 after `e5`, every row OK; every
mode of every part green (`lsq1` in part 2 on retry, a finding of its own:
[e7-results.md](e7-results.md) "CI"); build V1–V6 with 21 patches. The
criteria were not changed after the first CI run (49859543370).

## After the run of record

- 2026-12-17 (finding 5 of [e7-results.md](e7-results.md)): row 8's times
  count only datagrams sent after `t_r` (each payload carries its send time);
  a datagram sent before the restart and still in flight no longer shows as
  the delivery again. `e7_delivery` also prints how many of those arrived
  (`sent_before_restart_c2_to_s`, `sent_before_restart_s_to_c2`). The
  criterion is unchanged.
- Verified by CI run of record [49987462847](https://github.com/kidulinim/inim/actions/runs/49987462847)
  (commit `029c8b1`): every row OK; `sent_before_restart_*` 0 in every phase.

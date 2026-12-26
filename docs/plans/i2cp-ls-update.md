# I2CP LeaseSet update lost while the client creates one — fork patch 0017

Found by the F-6 CI run 48940194123 (commit 3149158): stand mode `e6` failed
criteria 1 and 5 with `leases=1` at every point; the 25 other modes passed.
F-6 (patch 0016) does not touch this path; the defect is in i2pd 2.61.0 and
in the current upstream `openssl` branch (2026-12-12).

## Problem

`I2CPDestination::PostCreateNewLeaseSet` asks the client for a LeaseSet
(RequestVariableLeaseSet, with the leases of the pool's inbound tunnels) and
sets `m_IsCreatingLeaseSet` until the client answers. Every LeaseSet update
that arrives meanwhile — each new inbound tunnel causes one — is logged as
`I2CP: LeaseSet is being created` and **dropped**; nothing asks again after
the answer. The LeaseSet then carries the leases of the moment of the first
request until the next tunnel event, up to the tunnel lifetime (10 min).

In run 48940194123 srv's first inbound tunnel for the owner session S came a
few milliseconds before the second: the request carried one lease, the
updates for the second tunnel (and three more) were dropped, and no further
request came in the 90 s the probe waits for two leases. In the green runs
both tunnels were ready before the request went out.

For INIM the same race publishes a LeaseSet with one lease right after start
(less reachable, one tunnel failure from unreachable) although the pool has
more tunnels.

## Fix (patch 0017)

- An update during a creation sets `m_LeaseSetUpdatePending` (atomic) and logs
  `I2CP: LeaseSet is being created, update queued`.
- When the client's LeaseSet is installed (`LeaseSetCreated`,
  `LeaseSet2Created`, also an unsolicited republish), a queued update asks for
  a new LeaseSet with the pool's current tunnels (`SetLeaseSetUpdated (true)`,
  the destination's normal update path) and logs
  `I2CP: Queued LeaseSet update, requesting a new LeaseSet`.
- A refused LeaseSet installs nothing and requests nothing; the creation
  timer still ends the session as before (F-12).

Clients see one more RequestVariableLeaseSet right after their answer. The
stand-in owners already keep `published` strictly increasing for that case
(ADR-018 C-3, `e1-probe.py`).

## Criteria — stand mode `lsq1` (fixed before the first run)

A session H on cli (I2CP over the Unix socket; inbound length 1, 3 inbound
tunnels, 1 zero-hop outbound — *amended, see below; was: outbound length 1*).
The probe holds its answer to the first request.

| # | Check |
|---|---|
| 0 | The first RequestVariableLeaseSet for H arrives within 90 s |
| 1 | While the probe holds the answer (at most 8 s; the router ends the session after 10 s), cli.log shows `I2CP: LeaseSet is being created, update queued` |
| 2 | After the answer a second request arrives within 10 s, with at least 2 leases and at least as many as the first; cli.log has `I2CP: Queued LeaseSet update, requesting a new LeaseSet` |
| 3 | The session stays up: in the 20 s after the second answer no `LeaseSet creation timeout expired` in cli.log, no SessionStatus other than created/updated, and no request loop: the further requests are no more than the inbound tunnels cli created since the probe's first answer *(amended, see below; was: at most one further request)* |

Plus V7 (srv identity via `Local address`) and the secret scan, as in every
mode. The F-6 run of record carries both patches: AC-P1-F06 needs `lsq1`
PASS as one of the stand modes, and `e6` PASS with its criteria unchanged.

### Amendment after the first CI run (48956980581, commit acc331e) — owner decision required

That run was red on `lsq1` row 3 only; the fix itself worked there (rows 0–2:
first request 1 lease, update queued, second request 0.0 s after the answer
with 2 leases), and `e6` hit the race again and passed through `0017` (first
request 1 lease, then 3). The criterion was wrong, not the router:

- **Row 3** allowed at most one further request in 20 s. cli's pool built two
  more inbound tunnels 15 s later (`Inbound tunnel 2219506948 / 2945323661 has
  been created`, 11:33:00); each correctly caused one request (3, then 4
  leases). New row 3: *the further requests in the 20 s are no more than the
  inbound tunnels cli created since the probe's first answer* (each new tunnel
  may cause one request; a request loop needs none), plus the unchanged
  creation-timeout and status checks. On that run's cli.log: 2 requests,
  2 new tunnels.
- **Setup of rows 1–2**: a local rerun with the first setup showed the other
  flaw: all three inbound tunnels were built before the session had an
  outbound tunnel, `PostCreateNewLeaseSet` waited on its readiness timer, and
  each update re-armed that timer, so the three updates became one request
  (3 leases) and nothing was queued — rows 1 and 2 failed although the fix was
  in. The session now uses a zero-hop outbound tunnel (`outbound.length=0`),
  which exists at once, so every inbound tunnel's update reaches
  `PostCreateNewLeaseSet` on its own and the later ones meet the held request.
  The checks of rows 0–2 are unchanged.

A loop mutation proves the new row 3 still catches a loop: MQ3 (request again
after every installed LeaseSet) — 3970 further requests in 20 s against 0 new
tunnels, row 3 red.

### Amendment after the runs of record 49534927143 and 49882418809 — owner decision 2026-12-17

Both runs of record passed `lsq1` only on its in-job retry, each time with
rows 1 and 2 red in the first attempt (`failed-lsq1-20261215T125610Z/`,
`failed-lsq1-20261216T202210Z/`); a retry in two runs of record in a row is
a finding ([ci-e1-parts.md](ci-e1-parts.md), "Close-out"). The router is not
the cause:

- **Two clocks.** The probe can hold an answer for at most 8 s: the router
  ends the session 10 s after a request (`I2CP_LEASESET_CREATION_TIMEOUT`).
  A pool builds missing tunnels only when it is managed, every 10–14 s
  (`TunnelPool::ManageTunnels`: `TUNNEL_POOL_MANAGE_INTERVAL` 10 s + up to
  4 s), and a build that failed is tried again at the next turn.
- **Both failures.** H's first round gave 1 of its 3 inbound tunnels (cli.log
  20:24:48 and 12:58:50): the first request came with it, and the hold ended
  8 s later with nothing queued. The other tunnels came together 15 s after
  the first (20:25:03, 12:59:05); the request they caused was answered at
  once, two more tunnels met its creation, and the router logged
  `update queued` twice and `requesting a new LeaseSet` once — rows 1 and 2's
  events, one round late. Row 3 passed in both.
- **So** when the first round gives one tunnel, rows 1–2 fail on any router;
  of the 15 runs of `lsq1` in the evidence branch, rows 1–2 failed in these
  two.

New procedure for rows 1–2 (rows 0 and 3 unchanged): the probe holds every
request, at most three, until cli.log shows `update queued` or 8 s pass; the
first hold that sees the line is the exercised one and later requests are
answered at once.

| # | Check |
|---|---|
| 1 | One of at most three held requests (each held at most 8 s) sees `I2CP: LeaseSet is being created, update queued` in cli.log; the probe prints which hold, its lease count and the holds before it |
| 2 | After that hold's answer a request arrives within 10 s, with at least 2 leases and at least as many as the held one; cli.log has `I2CP: Queued LeaseSet update, requesting a new LeaseSet` |
| 3 | As before, counted from the answer to the exercised hold |

**Local check of the new procedure** (2026-12-17, fork `0001–0021`,
test-hook build; the mutations built on the same series):

| Run | Holds | Result |
|---|---|---|
| fork 1 | hold 1 saw the line after 0.0 s | rows 0–3 OK; second request 0.0 s after the answer, 3 leases |
| fork 2 | hold 1, after 0.5 s | rows 0–3 OK |
| fork 3 | hold 1: nothing in 8.0 s (first tunnel and request at 05:04:48, the other tunnels at 05:05:03 — the pattern of both CI failures); hold 2 (request #2, 2 leases) saw the line after 0.5 s | rows 0–3 OK; the old procedure would have failed rows 1–2 here |
| fork 4 (final code) | hold 1, after 0.0 s | rows 0–3 OK (row 3: 1 further request, 2 new tunnels) |
| MQ1 | hold 1: nothing in 8.0 s; no further request in 60 s (the dropped updates are lost, H's LeaseSet keeps 1 lease) | rows 1, 2 red |
| MQ2 | hold 2 saw the line; no request after its answer | row 2 red |
| MQ3 | hold 1 saw the line; 4067 further requests in 20 s against 0 new tunnels | row 3 red |

### Amendment of 2026-12-22 (L1): a new session when nothing can be queued

Found while the fork patches 0023 and 0024 were checked locally: `lsq1`
failed rows 1–2 in 3 of 4 runs on `0001–0022` and in 3 of 7 with them. In
each all three inbound tunnels were there before the first hold or came with
the second request; the pool is then complete, no LeaseSet update follows,
and nothing can be queued whatever the router does.

Row 1 changed (rows 0, 2 and 3 unchanged): if no further request comes within
20 s, the probe closes the session and opens another with keys of its own,
which builds its tunnels anew; at most four sessions, the last one waits 60 s
as before. The probe prints the session and the hold that saw the line.

| Run | Result |
|---|---|
| `0001–0024`, five runs | rows 0–3 OK; four in session 1, one in session 2 |
| `0001–0022`, three runs | rows 0–3 OK; two in session 1, one in session 2 |
| MQ1 | nothing queued in four sessions: rows 1, 2 red |

### Amendment of 2026-12-26: the probe counted too late

Run 51983215973 (`5c7601e`) was red on `lsq1` alone, rows 1 and 2, in both
attempts: eight sessions, nothing queued in any. cli.log of the same sessions
has `update queued` twice and `requesting a new LeaseSet` once in each. The
router did what row 1 asks for, and the probe did not see it.

**Why.** The probe looks for lines that are new. What was there before it
counted when the request had arrived. The tunnels of one round come
milliseconds apart: on that runner the second and third tunnel's update was
in the log before the probe had counted, and passed for an old line. Whether
it sees the line depended on which of the two was faster.

**Since when.** Since the procedure of 2026-12-17; before it the probe looked
at the whole log. It also explains the sessions of 2026-12-22 ("nothing can
be queued any more"): each of them has the line in its log.

Every session of every run since then has the line in its first hold:

| Run | Sessions | The line in the first hold: cli.log | the probe saw it |
|---|---|---|---|
| 029c8b1, 5ce10ac, 398e076 | 1 each | 1 each | 1 each |
| 55f4e40, d9a89d4 | 1 each | 1 each | 0; passed with the second hold |
| d581f13 | 3 | 3 | 1, the third session |
| a5f3fb6 | 2 | 2 | 1, the second session |
| 5c7601e, both attempts | 8 | 8 | 0 |

**Now** it counts before the request can come: before the session is opened,
and before the answer to the hold before. Row 2 waits up to 2 s for the line
of the router's log thread, which may be written after the request is there.
The rows, the four sessions and the three holds are unchanged.

Local check, the binary of the red run (same SHA-256 as in its `env.txt`):

| Probe | Router | Result |
|---|---|---|
| before, 0.3 s late on purpose | fork | rows 1, 2 red: eight holds in four sessions saw nothing, cli.log has the line eight times, as in the run |
| now, 0.3 s late as well | fork | rows 0-3 OK, first hold of the first session |
| now, six runs | fork | rows 0-3 OK, each in the first hold of the first session, after 0.0 s |
| now | MQ1 | rows 1, 2 red, four sessions |
| now | MQ2 | row 2 red |

### Mutations (local, before the first run)

| # | Mutation | Expected red |
|---|---|---|
| MQ1 | upstream behaviour: the update is dropped, not queued | rows 1, 2 |
| MQ2 | queued, but `LeaseSet2Created` does not request again | row 2 |
| MQ3 | (with the amendment) request again after every installed LeaseSet: a loop | row 3 |

## Results

Run of record: [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875), commit `9cc50cf`, `lsq1` PASS with the amended row 3 and the zero-length outbound setup; `e6` PASS (`0017` caught the race in CI). See [f6-results.md](f6-results.md), section "Patch 0017".

Rows 1–2 with the procedure of 2026-12-17: run of record
[49987462847](https://github.com/kidulinim/inim/actions/runs/49987462847), commit `029c8b1`
in `main`: `lsq1` PASS at the first attempt (part 2, `e1_passed_on_retry:
none`); hold 1 exercised after 0.5 s (`update queued` x2), the next request
0.0 s after its answer with 3 leases and `requesting a new LeaseSet` x1;
row 3: no further request, no creation timeout. Other modes of the run: all
passed; `e3` (part 3) passed on retry — failed attempt
`failed-e3-20261217T063419Z/`: srv's tunnels failed their tests from 06:37
on and its tunnel builds timed out (250 in 06:38–06:46), so the streaming
open and every fresh sender failed (rows C0, 1–6); the retry passed in
5 minutes. The previous run of record had no `e3` retry, so by the CI rule
it is named here, not yet a finding ([ci-e1-parts.md](ci-e1-parts.md),
"Close-out").

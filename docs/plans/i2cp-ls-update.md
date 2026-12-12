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

### Mutations (local, before the first run)

| # | Mutation | Expected red |
|---|---|---|
| MQ1 | upstream behaviour: the update is dropped, not queued | rows 1, 2 |
| MQ2 | queued, but `LeaseSet2Created` does not request again | row 2 |
| MQ3 | (with the amendment) request again after every installed LeaseSet: a loop | row 3 |

## Results

Run of record: [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875), commit `9cc50cf`, `lsq1` PASS with the amended row 3 and the zero-length outbound setup; `e6` PASS (`0017` caught the race in CI). See [f6-results.md](f6-results.md), section "Patch 0017".

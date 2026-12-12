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
tunnels, 1 outbound). The probe holds its answer to the first request.

| # | Check |
|---|---|
| 0 | The first RequestVariableLeaseSet for H arrives within 90 s |
| 1 | While the probe holds the answer (at most 8 s; the router ends the session after 10 s), cli.log shows `I2CP: LeaseSet is being created, update queued` |
| 2 | After the answer a second request arrives within 10 s, with at least 2 leases and at least as many as the first; cli.log has `I2CP: Queued LeaseSet update, requesting a new LeaseSet` |
| 3 | The session stays up: in the 20 s after the second answer no `LeaseSet creation timeout expired` in cli.log, no SessionStatus other than created/updated, at most one further request (no request loop) |

Plus V7 (srv identity via `Local address`) and the secret scan, as in every
mode. The F-6 run of record carries both patches: AC-P1-F06 needs `lsq1`
PASS as one of the stand modes, and `e6` PASS with its criteria unchanged.

### Mutations (local, before the first run)

| # | Mutation | Expected red |
|---|---|---|
| MQ1 | upstream behaviour: the update is dropped, not queued | rows 1, 2 |
| MQ2 | queued, but `LeaseSet2Created` does not request again | row 2 |

## Results

See [f6-results.md](f6-results.md), section "Patch 0017".

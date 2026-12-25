# F-6 test matrix — runtime transit policy

Design: [`f6-transit-policy.md`](f6-transit-policy.md). Criteria are fixed
before the first CI run and not revised after it.

**AC-P1-F06 is COMPLETE when** one CI run of record on the commit in `main`
has V1–V8 ok (V2 including `test-transit: all checks passed` in both images,
V7/V8 including `tr1`), every row below OK, and all stand modes PASS: the
25 existing ones with their criteria unchanged, and `tr1`.

## Level 1 — unit test `tests/test-transit` (regular and test-hook images)

A control server on a `socketpair` (as `test-control`), the global
`RouterContext` and `Tunnels` without a running router service.

| # | Check |
|---|---|
| T1 | `hello` lists twelve operations (since [F-13](f13-netdb.md), 2026-12-24, fourteen: `netdb.put`, `netdb.get` too): the eight of F-8/F-5 and `transit.get`, `transit.set`, `router.subscribe`, `router.unsubscribe` |
| T2 | `transit.get`: `ok`; `enabled`, `share`, `max_tunnels`, `transit_tunnels`, `bandwidth`, `accepted`, `declined` (since F-14 also `routers`, `reachable`, `sessions`) are uints / bool as specified, `congestion` one of the four names; values equal the router state |
| T3 | `transit.set` `{enabled:false, share:20, max_tunnels:300}`: the response echoes them; `AcceptsTunnels ()`, the share ratio and `GetMaxNumTransitTunnels ()` hold them; a second set `{true, 100, 25000}` restores and is echoed |
| T4 | Refused with `bad_args`, router state unchanged: each of the three arguments missing; an extra key; `dest` present; `share` 101; `max_tunnels` 0 and 100 001; `enabled` not a bool; `share` negative (major type 1); `router.subscribe` with an unknown, repeated or empty event list |
| T5 | Connection A `router.subscribe` → snapshot with the state; connection B `transit.set` that changes the policy → B gets its response, A gets `{ev:"transit", reason:"control"}` with the new values and `seq` 1; B (not subscribed) gets no event |
| T6 | A `transit.set` with the current values → no event |
| T7 | The router changes the policy itself (`SetAcceptsTunnels (false)` as the SIGINT handler does) → A gets `{ev:"transit", reason:"router", enabled:false}` within 3 s; `seq` continues without a gap |
| T8 | `router.unsubscribe` → no further event on A |
| T9 | An F-5 `subscribe` and a router subscription on one connection share one `seq` sequence |
| T10 | `network.changed` (fork patch `0035`): an empty name, one over 128 bytes, a number, a `dest`, an unknown argument: `bad_args`; without a name and with one of 1 and 128 bytes: answered |

## Level 2 — stand mode `tr1` (test-hook image, 4 routers)

srv carries the control channel and is the router under test. The probe opens
I2CP sessions on cli with `explicitPeers` = srv, length 1, 2 inbound + 2
outbound: every build request of such a session goes to srv. Ordinary peer
selection would not do: one decline makes cli treat srv as a bad peer for
5.5 min (`PEER_PROFILE_DECLINED_RECENTLY_INTERVAL`), explicit peers skip that
check. The stand config keeps transit on (`share = 100`, `bandwidth = X`).

| # | Check |
|---|---|
| 0 | srv `hello` lists the four transit/router operations; `transit.get`: `enabled` true, `share` 100; `router.subscribe` gives a snapshot with the same policy |
| 1 | Transit on: session P1 becomes ready within 90 s; srv's `accepted` has grown by at least 2 and `transit_tunnels` ≥ 2 |
| 2 | `transit.set {false, 100, 25000}` → response `enabled` false, `congestion` `reject_all`; event `transit` (`control`, `enabled` false) |
| 3 | srv's `router.info` carries the cap `G` within 10 s |
| 4 | Transit off, session P2 opened: within 60 s srv's `declined` has grown by at least 2 against the transit.set response, `accepted` is unchanged; P2 is not ready |
| 5 | `transit.set {true, 50, 25000}` → `enabled` true, `share` 50, `congestion` not `reject_all`; event `transit` (`control`); `router.info` without `G` within 10 s |
| 6 | P2 becomes ready within 90 s and srv's `accepted` has grown |
| 7 | `transit.set {true, 50, 1}` with `transit_tunnels` ≥ 1 (event `transit`, `control`), session P3 opened: within 60 s `declined` has grown, `accepted` is unchanged, P3 is not ready |
| 8 | `transit.set` with `share` 101 → `bad_args`; then `transit.get` unchanged |
| 9 | With `transit_tunnels` ≥ 1, SIGINT to srv (graceful shutdown turns transit off) → event `transit` (`router`, `enabled` false) within 5 s |
| 10 | Event `seq` on srv's connection 1, 2, 3, 4 without gaps; the four events are those of rows 2, 5, 7, 9 |

Revision before any run (2026-12-12): the first draft of this table drove
builds through srv by ordinary peer selection; the profile rule above would
have stalled the rows after the first decline, so the sessions use explicit
peers.

Rows 4 and 7 are the acceptance proof: a counter of tunnels created must not
move while policy says no, and a counter of refusals must move, so the test
cannot pass on a quiet network. Row 9 needs transit tunnels: without them the
graceful shutdown ends within a second and the router closes the channel
before the 1 s watcher runs; the closed channel is then the signal (design,
"Router-side changes").

## Mutations (local, before the first run)

| # | Mutation | Expected red |
|---|---|---|
| M1 | `transit.set` does not apply `enabled` | T3; `tr1` 2, 4 |
| M2 | `transit.set` does not apply `share` | T3 |
| M3 | `transit.set` does not apply `max_tunnels` | T3; `tr1` 7 |
| M4 | Range check of `share` removed | T4 |
| M5 | No event after `transit.set` | T5 |
| M6 | Watcher disabled | T7 |
| M7 | Congestion cap not recomputed after `transit.set` | `tr1` 2, 3 |
| M8 | `accepted` counted for every record, refused or not | `tr1` 4, 7 |

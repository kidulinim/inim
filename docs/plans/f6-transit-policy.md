# F-6 — Runtime transit policy

Spec v0.11: Appendix A F-6 ("Runtime transit policy (enable, share %, max
tunnels)", §7.7), §7.7 (settings `transit.enabled`, `transit.share_percent`,
`transit.max_tunnels`, `transit.mobile_conditions`; "Map to i2pd `notransit`,
`share` and `limits.transittunnels`. Runtime change without restart is fork
requirement F-6"), §7 transport contract (`set_transit_policy` returns
`TransitApplied`; results distinguish "requested", "router-confirmed",
"failed"), ADR-009 ("Verification: … F-6 runtime update confirmation event").
Register: AC-P1-F06. Fork patch `0016`. Criteria:
[`f6-test-matrix.md`](f6-test-matrix.md); results:
[`f6-results.md`](f6-results.md).

The channel, framing, CBOR profile and request rules are those of F-8
([`f8-control-channel.md`](f8-control-channel.md)); events follow F-5
([`f5-events.md`](f5-events.md)). Protocol version stays 1.

## 1. What the pinned base does

| Setting (§7.7) | i2pd 2.61.0 | Read where | Changeable at run time |
|---|---|---|---|
| `transit.enabled` | `notransit` → `RouterContext::m_AcceptsTunnels` | transit thread, per build request record (`TransitTunnels::HandleBuildRequestRecords`) | only from the web console and I2PControl (both removed by F-7) and the SIGINT handler (graceful shutdown) |
| `transit.share_percent` | `share` → `RouterContext::m_ShareRatio` | `Transports::GetCongestionLevel`: transit bandwidth over `bandwidth × share` | no |
| `transit.max_tunnels` | `limits.transittunnels` → `Tunnels::m_MaxNumTransitTunnels` | `Tunnels::GetCongestionLevel`: transit tunnels over the maximum | no (web console only) |

Facts that shape the change:

- **Acceptance, not throttling.** A build request is refused (reply code 30)
  when transit is off, when the router has limited connectivity, or at random
  as congestion rises from medium to full — congestion being the larger of
  transit tunnels / maximum and transit bandwidth / (`bandwidth` × `share`).
  `share` does not slow down tunnels already running; it decides whether new
  ones are taken. Share 0 refuses every request.
- **Running tunnels are kept.** Switching transit off stops new tunnels;
  existing ones end on their own (`TUNNEL_EXPIRATION_TIMEOUT`, 11 min, or 2 min
  when idle). Upstream graceful shutdown relies on exactly this.
- **RouterInfo cap.** With transit off or share 0 the router's RouterInfo
  carries the congestion cap `G` (reject all). Upstream recomputes it every
  11 min ± 130 s (`ROUTER_INFO_CONGESTION_UPDATE_INTERVAL`), so after a change
  the cap would lag by up to 13 min. The RouterInfo reaches floodfills on the
  normal publish schedule (39 min) and peers on new connections.
- **Threads.** The three fields are plain `bool` / `int` / `uint32_t`, written
  by one thread and read by the transit and tunnel threads: a data race. The
  SIGINT handler writes `m_AcceptsTunnels` inside the signal handler, so
  nothing that allocates or posts may be attached to that setter.
- `Tunnels::SetMaxNumTransitTunnels` ignores 0;
  `TransitTunnels::GetNumTransitTunnels` reads `std::list::size ()` of a list
  the transit thread modifies (another race).

## 2. Change (patch `0016`)

### 2.1 Router (libi2pd)

- `RouterContext::m_AcceptsTunnels` → `std::atomic<bool>`, `m_ShareRatio` →
  `std::atomic<int>`, `Tunnels::m_MaxNumTransitTunnels` →
  `std::atomic<uint32_t>` (lock-free, so the SIGINT handler's store stays
  async-signal-safe). `Tunnels::GetCongestionLevel` loads the maximum once.
- `TransitTunnels`: an atomic count of transit tunnels (kept next to the list,
  read by `GetNumTransitTunnels`), and two counters since start: **accepted**
  (a transit tunnel was created for our record) and **declined** (our record
  was answered with a refusal, whatever the reason: policy, congestion,
  bandwidth, duplicate next hop, existing tunnel id).
- `RouterContext::SetTransitPolicy (accepts, share, maxTunnels, done)` and
  `RouterContext::GetTransitState (done)`: posted into the router's own thread.
  `SetTransitPolicy` stores the three values, recomputes the congestion cap
  at once (`UpdateCongestion`; the cap is written into our RouterInfo, which
  is then published on the normal schedule), reads everything back and calls
  `done` with the state. Without a running router service (unit tests) both
  run inline and skip the RouterInfo.
- `TransitState`: `accepts`, `share`, `maxTunnels`, `transitTunnels`,
  `congestion` (the cap in our RouterInfo), `bandwidth` (KBps, read-only),
  `accepted`, `declined`.

### 2.2 Control channel

Four operations without `dest` (router-level; a `dest` key is `bad_args`):

| `op` | Arguments | Result |
|---|---|---|
| `transit.get` | — | the transit state; since F-14 also how the router stands in its network: `routers` it knows, those of them it may open a session to (`reachable`), `sessions` it has |
| `transit.set` | `enabled` (bool), `share` (uint 0…100), `max_tunnels` (uint 1…100 000), all required | the transit state read back in the router thread after applying: the "router-confirmed" result of §7 |
| `router.subscribe` | optional `events` [text…] (`"transit"`; all if absent) | the transit state (snapshot) |
| `router.unsubscribe` | — | — |

Transit state fields: `enabled`, `share`, `max_tunnels`, `transit_tunnels`
(running now), `congestion` (`low` \| `medium` \| `high` \| `reject_all`: the cap
in our RouterInfo), `bandwidth` (KBps), `accepted`, `declined`.

Event (router-level, no `dest`):

```text
{ t: "ev", ev: "transit", seq, enabled, share, max_tunnels, reason }
```

- `reason` is `control` after a `transit.set` that changed the policy (from any
  connection), `router` when the router changed it itself — today only the
  graceful shutdown on SIGINT, which turns transit off.
- Only changes are reported; a `transit.set` with the current values sends no
  event (its response is the confirmation).
- `seq` is the connection's F-5 event counter (one sequence, no gaps).
- Router-side changes are found by a 1 s timer in the control thread that
  compares the three atomics with the last state it reported; it pauses while
  a `transit.set` is in flight, so a change is never reported twice. Nothing
  may be called from a signal handler, so polling is the only safe way to
  learn of the SIGINT change. With no transit tunnels the graceful shutdown
  ends within a second, often before the timer runs; the router then closes
  the control channel, and the closed channel is the signal. With transit
  tunnels the shutdown waits for them (up to 10 min) and the event arrives.
- The response of `transit.set` goes out before the event it causes.
- `hello` lists twelve operations: the eight of F-8 and F-5, and the four above
  (fourteen since [F-13](f13-netdb.md), 2026-12-24).

### 2.3 What F-6 does not do

- **Running transit tunnels are not cut.** After `enabled = false` the
  response reports `transit_tunnels`; they end within 11 min. Cutting them
  would break other users' tunnels at once; whether the mobile "unmetered and
  charging only" rule needs it is for E-8 (Android resource use) to measure.
- **No persistence.** The core persists the profile setting (§7.7) and writes
  `notransit` / `share` / `limits.transittunnels` into the config it generates
  at start; a restart applies the config.
- **No `bandwidth` change.** `share` is a percentage of the configured
  `bandwidth`; the state reports it.
- **Mobile conditions** (unmetered and charging) are evaluated by the core,
  which calls `transit.set`.
- **No early RouterInfo publish.** Publishing at every policy change would make
  the publish times follow the user's charger; the cap is current locally and
  goes out on the normal schedule.

## 3. Verification

Unit test `tests/test-transit` (both images): the operations, argument
checks, applied values, events and the watcher. Stand mode `tr1` (test-hook
image): the real acceptance code on a 4-router network — no transit tunnel
is accepted while transit is off, requests are declined, tunnels are accepted
again after it is back on, the limit refuses new tunnels, our RouterInfo file
carries `G` while transit is off, and the graceful-shutdown change arrives as
an event. Details: [`f6-test-matrix.md`](f6-test-matrix.md).

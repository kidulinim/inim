# ADR-009: Transit policy

Status: accepted but for a phone's conditions (Phase 7, E-8). Phase 5 patch P5.6 implements it for `inimd`: [p5-plan.md](../plans/p5-plan.md) §10

## Context
Transit tunnels are a user option (spec 7.7). Share percentage user-controllable. F-6 allows runtime change; otherwise UI must say a restart is required.

## Decisions
- Defaults: enabled=true on desktop/headless (share 50%), enabled=false on Android (if the user enables it: share 20%, unmetered-and-charging-only by default).
- Map to i2pd `notransit`, `share`, `limits.transittunnels`; changed in the running router over the control channel (F-6).
- Tunnel length default 3 hops; below 2 requires explicit expert setting; quantities tuned in E-8.
- UI MUST explain trade-off: transit adds cover traffic and helps the network but costs battery and data; a router without transit can be told from others: its RouterInfo has the cap `G`.
- **Kept outside the encrypted database** (P5.6): the router starts before the profile is unlocked, and would relay by the default until then. What cannot be read means off.
- **Kept first, then the router is told**, by one task; `router_confirmed` or `saved`. A router counts as ready once it has it so.
- The owner's. A program may have the right `transit.configure` (spec §10.3) since P6.7; each change it wants waits for the owner's yes unless the owner has said otherwise, and it is told no number of the router's: whoever has a router switched sees by it whose it is ([ADR-015](ADR-015-agent-api.md) §4).

- **On a phone (owner, 2026-12-25; F-14):** a router is hidden or relays, never
  both ([f14-hidden-router.md](../plans/f14-hidden-router.md) §6). Transit is
  switched on by hand; charging or an unmetered network never does it: a router
  that switched by itself would start anew at every charger and tell the network
  every evening that it is at home. The conditions only pause transit. In another
  network the router is hidden again.

## Verification
E-8 (Android resource use: transit on/off, battery) and F-6 runtime update confirmation event.

F-6 part implemented in fork patch `0016` (2026-12-12): `transit.set` answers
with the state read back in the router thread (the "router-confirmed" result of
spec §7.7; `bad_args` or `stopped` is "failed"), and the `transit` event reports
every change, also the router's own (graceful shutdown). The values map to
`notransit`, `share` and `limits.transittunnels` as above; running transit tunnels
are not cut (E-8 measures whether the mobile rule needs that). Criteria and results:
[f6-test-matrix.md](../plans/f6-test-matrix.md), [f6-results.md](../plans/f6-results.md).

Verified (F-6 part): CI run of record
[48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875), commit `9cc50cf`, 27/27
modes, stand mode `tr1` rows 0–10 OK; AC-P1-F06 COMPLETE. The E-8 part is open.

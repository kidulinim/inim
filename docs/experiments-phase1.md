# Phase 1 experiment plan (Appendix C of the specification)

All experiments run against the pinned i2pd fork (two independent routers) and produce log evidence without secrets.

| ID | Question | Pass criterion | Status |
|---|---|---|---|
| E-1 | Secret LeaseSet with DH auth between two independent routers works end-to-end | Authorized connects; unauthorized fails; after key removal no further delivery, also over an established session; no secrets in logs | **PASSED** — [results](plans/e1-results.md), [criteria](plans/e1-test-matrix.md) |
| E-2 | Key ring (F-1) with >= 20 remote Destinations on one session | Correct key per peer; no cross-use | **PASSED** — stand mode `e2`, CI run 47915914631 — [criteria](plans/e2-test-matrix.md), [results](plans/e2-results.md) |
| E-3 | Datagram2/3 vs streaming: latency (cold/warm), delivery rate, throughput, MTU | Decides ADR-002 | **PASSED** — stand mode `e3`, 28/28 modes in CI run [49144302859](https://github.com/kidulinim/inim/actions/runs/49144302859), ADR-002 decided A (datagram-first) — [criteria](plans/e3-test-matrix.md), [results](plans/e3-results.md) |
| E-4 | Can a server reply to a client whose LeaseSet it cannot decrypt? | Documented; enrollment works either way | **PASSED** — stand mode `e4`, CI run 48239812765 — [criteria](plans/e4-test-matrix.md), [results](plans/e4-results.md) |
| E-5 | Runtime revoke: time to effect, cached LeaseSet, active sessions | Matches 7.9 claims or the claims are corrected | **PASSED** — stand mode `e5` and fork patch `0021`, CI run 49534927143 — [design](plans/e5-revoke.md), [criteria](plans/e5-test-matrix.md), [results](plans/e5-results.md) |
| E-6 | Maximum client entries per Encrypted LeaseSet; padding behavior | Capacity published | **complete** — T ≤ 82 (client entries + leases; LS = 711 + 40·T bytes), CI run 48338477670 24/24 PASS — [results](plans/e6-results.md), [criteria](plans/e6-test-matrix.md) |
| E-7 | Router/core restart persistence of Destination + authorization | No key regeneration | **PASSED** — stand mode `e7` (part 4), CI run [49882418809](https://github.com/kidulinim/inim/actions/runs/49882418809); delivery again 25–56 s after each restart — [design](plans/e7-restart.md), [criteria](plans/e7-test-matrix.md), [results](plans/e7-results.md) |
| E-8 | Android resource use: tunnel quantities, transit on/off, battery | Defaults chosen | planned |
| E-9 | Traffic audit | Only router link-layer traffic, reseed, INIM data | **PASSED** — stand mode `e9` with stock i2pd floodfills (part 5) and the cold start in the build job, CI run [49882418809](https://github.com/kidulinim/inim/actions/runs/49882418809); violations 0 — [design](plans/e9-traffic-audit.md), [criteria](plans/e9-test-matrix.md), [results](plans/e9-results.md) |
| E-10 | Does a Datagram path accept >= 8 KB reliably; fragmentation thresholds | MTU fixed | **PASSED** — stand mode `e10`, 29/29 modes in CI run [49229625256](https://github.com/kidulinim/inim/actions/runs/49229625256); frame size 6571 B (7 tunnel messages); in the Phase 1 gate (owner, 2026-12-14) — [criteria](plans/e10-test-matrix.md), [results](plans/e10-results.md) |
| E-11 | OpenMLS/MDK cost at 100/1000/5000/10000 members on mid-range phone + desktop | Tier B cap + commit-window defaults chosen | planned |
| E-12 | Hub fan-out over I2P (single hub + tree; hub disappearance) | Tier B/C distribution design chosen | planned |

Each experiment updates ADR-002 (data plane) or Appendix B (LeaseSet/I2CP option map) when it completes. Status is tracked in [PROJECT-STATUS.md](PROJECT-STATUS.md).

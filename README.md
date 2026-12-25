# INIM

Privacy-focused, **fully anonymous**, end-to-end encrypted messenger for humans and agents. Encrypted private messengers are common; a messenger that is also truly anonymous — hiding who talks to whom — is not. INIM is the first: there is no comparable product. Android-first, built around Marmot/MLS via MDK on OpenMLS, with Nostr-compatible identity and I2P-only transport over Secret (encrypted) LeaseSets with per-client authorization.

**Technical specification (single source of truth):** [v0.12](docs/spec/I2P-Messenger-Technical-Specification-v0.12.md).

> **Current state:** research and transport proof of concept. Phase 1 is active; experiment E-1 (Secret LeaseSet with per-client DH authorization) has passed; the F-4 router allowlist (ECIES-X25519 static keys) has passed its CI run; ADR-018 (the core builds the Encrypted LeaseSet over I2CP, accepted 2026-12-07) and the F-12 router side have passed their CI run; F-8 (I2CP and the control channel on Unix sockets, no TCP listener) has passed its CI run; F-5 (events on the control channel, incl. LeaseSet verification) has passed its CI run; E-6 has passed (capacity T ≤ 82). F-9 (Datagram2/3 over I2CP with a router-side sender check, patch `0012`) has passed its CI runs; F-6 (runtime transit policy) has passed its CI run; F-10 (embedded router and Android library, patch `0019`) and E-3 (datagrams against streaming, ADR-002 decided A) have passed their CI runs; so have E-10 (frame size), Appendix B (patch `0020`), E-5 (runtime revoke, patch `0021`), E-7 (restart persistence) and E-9 (traffic audit with stock i2pd floodfills). The Rust core's Phase 2 skeleton and experiment E-0 (the MDK engine over an INIM transport stand-in, spec v0.12) are implemented and pass locally and on CI (their `build-core` run of record: [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254)). No production-ready messenger is claimed.

## Project dashboard

| Item | Status |
|---|---|
| Specification baseline | v0.12 |
| Current phase | **Phase 4 — enrollment and real I2P transport** (started 2026-12-17 before the Phase 1 gate, owner decision; [plan](docs/plans/p4-plan.md)); beside it since 2026-12-24 **Phase 5 — messaging reliability** (owner decision; [plan](docs/plans/p5-plan.md)) and **Phase 6 — Agent API and MCP** (owner decision; [plan](docs/plans/p6-plan.md)) |
| Last milestone | **E-7 and E-9 passed** — restart persistence of Destination and authorization; traffic audit, interop with stock i2pd floodfills; CI run of record [49882418809](https://github.com/kidulinim/inim/actions/runs/49882418809) ([E-7](docs/plans/e7-results.md), [E-9](docs/plans/e9-results.md)). Before: Phase 3 done (13 of 13), run [49811179607](https://github.com/kidulinim/inim/actions/runs/49811179607) |
| Next | Phase 4 WP3 (`inim-transport`: lanes, enrollment and link Destinations over the fork, ADR-025; patch 0, the ADR-025 types, complete, CI run 50238780248; patch 1a, fork patch 0022, complete, CI run 50369181117; patch 1b, the transport on the stand, complete, CI run 50471295504 — closes AC-T-08; patch 1c, revocation on the stand, complete, CI run 50507866518 — closes AC-T-06, AC-T-07, AC-T-09, D05; patch 2, lanes, complete, CI run 50534702140 — closes D09, AC-T-31; WP3 complete) and, in parallel, WP4 (contact establishment: patch B1, one-time invitations on the simulated network, complete, CI run 50348896434; patch B2, the public link, the blocklist and the revocation of a contact in the node, complete, CI run 50486313452 — no row closes before the stand; patch C1, credential rotation, complete, CI run 50519613258; patches C2, C2b and D1 complete; patch D2, WP4's rows on the fork stand, complete, CI run 50760431926 — closes D03, D04, D06, D08, AC-T-04, AC-T-05, AC-T-10, AC-T-30; patch D3 complete, CI run 51124962007; patch D4 complete, CI run 51305656262; patch D10.1, discovery by npub through a request box on the simulated network, complete, CI run 51442106032; the fork's side of it, F-13, complete (WP3 patch 6, CI runs 51544051631, 51544035948), the transport's side complete (WP3 patch 7, CI run 51602249037); on the stand, patch D10.2, complete, CI run 51684346316 — closes D10, AC-T-32; WP4 complete); WP6 (two real routers end to end, then the real I2P network), which closes Phase 4's last row; beside it Phase 6 (programs and AI agents: patch P6.1, tokens and rights of their own, complete, CI run 51695187946 — closes AC-P6-D05, D07; next P6.2a, a text once and only once); WP1 (`inim-i2cp`, CI run 50139658594), WP2 (`inim-els`, the Encrypted LeaseSet builder, CI run 50167011729) and WP4 patch A (contact wire formats frozen, ADR-025; CI run 50192144451) complete; **E-8** on the owner's tablet and the Phase 1 gate review when the tablet is free; Phase 0 sign-off; see Parallel work |
| Phase 0 exit gate | open — pins and E-0 verified by CI run [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254); sign-off (AC-P0-06) pending |
| Phase 1 exit gate | open |
| **Completion** | **≈ 40 %** of the project (effort estimate); criteria register: **83 of 160 (51 %)** |
| Latest status audit | 2026-12-25 ([register](docs/PROJECT-STATUS.md)) |

**How the figure is made.** [`docs/PROJECT-STATUS.md`](docs/PROJECT-STATUS.md) lists every finite requirement of spec v0.12 through Phase 12 once (160 criteria) with its status and evidence; only COMPLETE counts, so the criteria figure is 83 of 160. Because a criterion count treats a one-line deliverable like a whole experiment, the register also gives an effort-weighted estimate: Phase 0 about 80 % done, Phase 1 about 92 % (E-8 and the gate review left), Phase 2 done, Phase 3 done (run of record 49811179607), Phase 4 about 88 % (WP1 … WP5 done, discovery by npub among them; WP6, two real routers end to end, not started; its weight raised for the public contact link, lanes and discovery by npub, owner 2026-12-17), Phase 5 about 40 % (its first two patches: "delivered" means stored, the outbox), Phase 6 about 20 % (its first of seven patches: programs with a token and rights of their own), Phases 7–12 not started → ≈ 40 % of the total.

## What INIM is intended to provide

- End-to-end encrypted messaging using the Marmot/MLS design implemented through MDK/OpenMLS.
- Nostr-compatible `npub` identity, including deliberate import support for existing Nostr identities.
- I2P-only messaging over Secret LeaseSets with per-client authorization.
- No mandatory relays or public servers for the initial peer-to-peer design.
- One profile-owning core process; Android, CLI, Agent API and MCP are clients of that owner.
- Private groups, reliable delivery, file/voice transfer and later group hubs, subject to their own phases and ADRs.

## Architectural rules

- Reuse Marmot/MLS cryptography as produced by MDK; do not silently alter the protocol.
- MLS protects content and group membership; I2P protects the network path and transport access.
- No clearnet messaging path, push fallback, STUN/TURN, public relay, analytics or clearnet update check. See the specification for the documented reseed/router-link exceptions.
- A single core process owns each profile.
- Message content is untrusted data, never executable instructions.
- Transport authorization and MLS group-member removal are separate operations.
- Fail closed on missing authorization, peer-key mismatch, unsupported mandatory capabilities or unresolved Secret LeaseSets.

## Current work — Phase 1

### Done

- **i2pd fork** on the pinned base i2pd-hardened 3.0.0.1-hardened2 (upstream 3.0.0.1 and later corrections; before 2026-12-24: 2.61.0), twenty-five patches ([details](i2pd-fork/README.md); `0013`, `0017`, `0018` and `0023`, named below, are in the base now):
  - `0001` F-1 — per-peer client-auth key ring keyed by the blinded identity; fail-closed (no legacy shared-key mode, ADR-019); removing a key evicts the cached LeaseSet and revokes the peer's ECIES sessions and tag sets;
  - `0002` F-11 — I2CP lookup of blinded (b33) destinations with the session's key ring; `i2cp.leaseSetPrivKey` refused;
  - `0003` test-only hooks for E-1 (key-ring preload, live key removal), compiled only with `-DINIM_TEST_HOOKS`;
  - `0004` F-4 — inbound allowlist by the sender's ECIES-X25519 static key in the New Session handler: unknown and anonymous senders dropped before the payload is decrypted, an allowlisted key accepted only after the payload AEAD succeeds, ElGamal new sessions dropped, no reply, rate-limited counters; removing a key revokes its sessions;
  - `0005` test-only live allowlist control for the F-4 stand, compiled only with `-DINIM_TEST_HOOKS`;
  - `0006` F-4 — the allowlist options are also read for I2CP sessions (the INIM path; before, only server tunnels read them);
  - `0007` F-12 (ADR-018) — the router accepts an Encrypted LeaseSet that the core built and signed with per-client DH auth: it reads it through the self entry, checks signature, identity, key and the UTC day, and publishes it under the right store hash; anything else is refused;
  - `0008` F-8 — I2CP on a Unix socket (mode `0600`, same uid only; TCP only with `i2cp.tcp = true`; `socketpair` for an embedded router) and the INIM control channel next to it: strict CBOR frames, key ring and allowlist changed at run time in the destination's thread ([results](docs/plans/f8-results.md), [criteria](docs/plans/f8-test-matrix.md));
  - `0009` F-5 — events on the control channel (readiness, LeaseSet published / verified, session up / down, drop totals) after `subscribe`; the router's check of its published Encrypted LeaseSet now compares the floodfill's copy (ADR-018 fact 6). PASSED in CI run 48239812765 ([design](docs/plans/f5-events.md), [results](docs/plans/f5-results.md), [criteria](docs/plans/f5-test-matrix.md));
  - `0010` test-only reply path of `DatabaseLookup` for the E-1 stand, compiled only with `-DINIM_TEST_HOOKS`: E-1 cases 5 and 6 now tell the client's lookups from the server's own publish verification ([note](docs/plans/e1-test-matrix.md#case-5--key-removed-while-a-leaseset-is-cached));
  - `0011` E-6 — LeaseSet size limits: DatabaseStore messages sized to the LeaseSet (upstream backport), `LeaseSet2::VerifySignature` without writing before its buffer, F-12 refuses an Encrypted LeaseSet over 4040 bytes ([results](docs/plans/e6-results.md));
  - `0012` F-9 — Datagram2/3 over I2CP: I2CP passes them through; with the session option `inim.requireDatagramSender` a Datagram2/3 reaches the core only with a router-proven sender (bound to the delivering ratchet session's static key through the sender's LeaseSet, or a Datagram2 signature over the target's hash); spoofed senders dropped and counted; I2CP payload limit (upstream backport: a 63–65 KB `SendMessage` overflowed the router's buffer). PASSED in CI run 48447136011 ([design](docs/plans/f9-datagrams.md), [results](docs/plans/f9-results.md), [criteria](docs/plans/f9-test-matrix.md));
  - `0013` hardening — the static key of a remote LeaseSet is read only for X25519-based key types (datagrams, streaming, LeaseSets from a ratchet session); unit test `test-ratchet-static-key`;
  - `0014` F-7 — unused surfaces not built (HTTP/SOCKS proxies, SAM, BOB, web console, I2PControl, UPnP, shared destination, address book); `0015` F-8 amendment — an I2CP or control-channel start error stops the router. PASSED in CI run 48783172815 ([results](docs/plans/f7-results.md));
  - `0016` F-6 — runtime transit policy over the control channel (`transit.get`, `transit.set` with the state read back in the router thread, `transit` event); stand mode `tr1` ([design](docs/plans/f6-transit-policy.md), [results](docs/plans/f6-results.md));
  - `0017` I2CP fix — a LeaseSet update that comes while the client creates a LeaseSet is queued, not lost; stand mode `lsq1` ([plan](docs/plans/i2cp-ls-update.md));
  - `0018` logger fix — `Log::Stop ()` without a lost wakeup or a racing flush (a router refusing to start sometimes never exited); unit test `test-log-stop` ([plan](docs/plans/log-stop.md));
  - `0019` F-10 — the router as a library inside the app's process: C API `daemon/InimEmbed.h` (`libi2pdembed.a`), I2CP and control channel over socketpair ends only, no listener; Android library `libinim_i2pd.so`, reproducible. PASSED in CI run 49121345409 ([design](docs/plans/f10-embedded-android.md), [results](docs/plans/f10-results.md));
  - `0020` Appendix B (B-01, B-03) — an I2CP session that can publish its LeaseSet must require a client-built Encrypted LeaseSet2 with DH auth (refused at creation otherwise; a reconfigure cannot make it public), and F-12 refuses PSK client auth; unit test `test-i2cp-session-options`, stand mode `apb` ([design](docs/plans/appendix-b.md), [results](docs/plans/appendix-b-results.md));
  - `0021` F-4 both ways (E-5) — with the allowlist on, a destination neither opens nor uses a session to a key that is not on it; a send to a revoked contact gets `MessageStatus` 5; unit test `test-allowlist-outbound`, stand mode `e5` ([design](docs/plans/e5-revoke.md), [results](docs/plans/e5-results.md));
  - `0022` pinned remote keys, `0024` revocation of every session of a contact ([details](i2pd-fork/README.md));
  - `0026` no lookup of a contact by its constant identity hash; `0027` a lane's first tunnels are not built through another lane's; `0028` a message does not lie in the router until the next one comes; `0029` F-13 — `netdb.put` and `netdb.get`, the core's own LeaseSets in I2P's network database, on which finding a person by npub stands; `0030` a router that knows one floodfill and has no tunnels no longer crashes on a LeaseSet request; stand modes `nd1`, `nh1` ([design, criteria](docs/plans/f13-netdb.md)).
- **CI** (`build-i2pd-fork`, manual dispatch): applies the series on the pinned commit, builds regular and test-hook images, runs unit tests and the stand suite (10 E-1 modes, 3 F-4 modes, 4 ADR-018 modes, 2 F-8 modes, 2 F-5 modes, E-2 `e2`, E-4 `e4`, E-6 `e6`, F-9 `dg1`, E-3 `e3`, E-10 `e10`, F-6 `tr1`, `0017` `lsq1`, Appendix B `apb`, E-5 `e5`, E-7 `e7`, E-9 `e9`, F-13 `nd1`, `0026` `nh1`: 35 modes) in five parallel parts, under an hour per run; E-9's cold start runs in the build job ([ci-e1-parts.md](docs/plans/ci-e1-parts.md)); every run is recorded in the `ci-evidence` branch and checked by validators V1–V8.
- **E-1 passed** — [results](docs/plans/e1-results.md), [criteria](docs/plans/e1-test-matrix.md):

| Case | Mode(s) | Result |
|---|---|---|
| 1 Right key | case1, case1b | resolves to the server's identity; message received |
| 2 Wrong key | case2 | fails closed |
| 3 No key | case3 | fails closed (ADR-019) |
| 4 Key removed, established two-way session | case4 (+ control case4nc) | session revoked (1→0), no further delivery, re-resolve fails |
| 5 Key removed, cached LeaseSet | case5 (+ control case5nc) | cache evicted, re-resolve fails |
| 6 LeaseSet expired | case6 | a send makes the router look it up by the hash of the day, never by the identity hash; a fresh HostLookup reaches the network; both delivered (since patch `0026`; before: sends fail with NoLeaseSet until the HostLookup) |
| 7 LeaseSet without per-client auth | case7 | rejected |

### Next

1. **Phase 4** ([plan](docs/plans/p4-plan.md)): WP1 I2CP and control-channel client in Rust, WP2 the Encrypted LeaseSet builder and WP3 the transport with lanes (done), contact establishment (invitations, the new public contact link and discovery by npub alone, through a request box), `inimd` running the router (WP5a) and the node, two real routers. Owner decisions of 2026-12-17 in [ADR-005](docs/adr/ADR-005-card-invitation-enrollment.md), [ADR-023](docs/adr/ADR-023-lanes.md) and [ADR-024](docs/adr/ADR-024-discovery-by-npub.md). **E-8** (Android resource use) and the Phase 1 gate review follow when the owner's tablet is free.
2. Phase 0 leftovers: the Phase 0 sign-off (AC-P0-06); the `build-core` run of record for the pins and E-0 is done (AC-P0-01/02/07, run 49204527254).

### Parallel work — what another reviewer/coder can take now

Full map, dependencies and rules: [PROJECT-STATUS.md → Parallel work](docs/PROJECT-STATUS.md#parallel-work--what-can-be-coded-independently-now).

| Lane | Can start now (independent of each other) | Must wait |
|---|---|---|
| **L1 fork** — i2pd patches, serial | F-10 done (patch `0019`, run 49121345409); patch `0020` (Appendix B, B-01/B-03) done (run 49414963486); fork items of Appendix A done, F-3 is the core's (L3); base moved to i2pd-hardened 3.0.0.1-hardened2 on 2026-12-24 ([why](docs/plans/i2pd-base-3.0.0.1.md)); next F-13, the network database slots of ADR-024 | — |
| **L2 stand** — experiments, parallel | E-4 done (mode `e4`, run 48239812765), E-6 done (mode `e6`, run 48338477670), E-3 done (mode `e3`, run 49144302859, ADR-002 decided A); E-10 done (mode `e10`, run 49229625256, frame size 6571 B); Appendix B done (mode `apb`, patch `0020`, run 49414963486); E-5 done (mode `e5`, patch `0021`: F-4 both ways, run 49534927143); E-7 done (mode `e7`, run 49882418809), E-9 done (mode `e9` with stock floodfills, cold start in the build job, run 49882418809) | E-8 after a device (F-10's run of record done: 49121345409) |
| **L3 Rust core** — `crates/`, parallel to L1/L2 | Phase 2 done — run [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254); Phase 3 (the INIM binding, ADR-021; [results](docs/plans/p3-results.md)) done — run [49467038526](https://github.com/kidulinim/inim/actions/runs/49467038526); AC-P3-D07 COMPLETE — run [49757417238](https://github.com/kidulinim/inim/actions/runs/49757417238) (commit `3f34c5d`; owner decision 2026-12-16): finding 9 was three causes, all fixed — a removed member never told (9c), a stale rejoin offer (9a, frame `OFFER_STATE`), the engine counting witnesses by local history (9b, INIM's MDK fork, now `v0.23.0-inim.2`, ADR-022); E-5's status 5 handled in the binding; V1: 20 consecutive local runs clean (400 seeds) after finding 11 (a removed member's node failing on an ACK) and finding 12 (MDK reusing a returning member's sender-ratchet generations; fork `v0.23.0-inim.2`) were fixed | Phase 3 done (AC-T-17 and AC-T-22 by L2 for L3, run 49811179607); next Phase 4 |

Rules in short:
- L1 patches are numbered in merge order.
- An L2 branch only adds its own blocks to the shared stand files.
- L3 touches nothing under `i2pd-fork/`.
- Each branch updates only its own register rows; the later commit recomputes the tallies.

Owner decision (2026-12-14): E-10 belongs to the Phase 1 exit gate.

### Phase 1 exit gate (§13)

- [x] ADR-002 decided from E-3 (A, datagram-first; CI run 49144302859)
- [x] Appendix B filled with verified behaviour (two-router test and non-secret logs per row) — CI run 49414963486
- [ ] All Phase 1 experiments complete (E-1 ✔, E-2 ✔, E-3 ✔, E-4 ✔, E-5 ✔, E-6 ✔, E-7 ✔, E-9 ✔, E-10 ✔; E-8 open)
- [ ] Fork requirements built and tested with CI evidence
- [ ] Gate review signed off

## Full roadmap — specification §13

The descriptions below follow §13. Phase 13+ is open-ended, not a finite numbered phase.

| Phase | Scope | Status |
|---|---|---|
| 0 | Pinning, ADRs, experiment plan; resolve blocking `[TV]` items; E-0 | IN PROGRESS — 6/7 criteria; pins and E-0 verified by run 49204527254; sign-off left |
| 1 | i2pd fork and transport proof of concept; experiments E-1…E-10 (E-10 by owner decision, 2026-12-14) | IN PROGRESS — 31/33 criteria (E-1, E-2, E-3, E-4, E-5, E-6, E-7, E-9, E-10, F-1…F-12 — F-3 by the core in Phase 4 WP2, ADR-002, ADR-018, Appendix B B-01…B-07, the E-10 gate decision); left: E-8, the gate review |
| 2 | Core skeleton, identity, storage, daemon and minimal CLI: `inimd`, `inim info`, identity import/export, SQLCipher, Keystore, migrations, lock/unlock | DONE — 7/7, verified by `build-core` run [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) |
| 3 | Marmot engine (MDK) over a simulated transport: the INIM I2P binding (ADR-021), KeyPackages, 1:1/groups, Welcome/commit/application messages, profiles, persistence with the store-of-record split, convergence and crash-injection tests, engine conformance vectors | DONE — 13/13 criteria (D01…D09, AC-T-16, AC-T-17, AC-T-22, AC-T-23; run of record 49811179607) |
| 4 | Enrollment and real I2P transport; ContactCard, Invitation and public contact link, discovery by npub, Enrollment, credential rotation, allowlist, `transport.offer`, lanes, two real routers | IN PROGRESS — planned 2026-12-17 ([plan](docs/plans/p4-plan.md)); 20/23 (AC-T-01; AC-P4-D01, D02, AC-T-02, AC-T-03 on the simulated network; AC-T-08; AC-T-06, AC-T-07, AC-T-09, D05; D09, AC-T-31; D03, D04, D06, D08, AC-T-04, AC-T-05, AC-T-10, AC-T-30 on the stand) |
| 5 | Reliability: Frames, fragmentation, outbox/inbox, ACK levels, dedup, retry, sync; restart/offline/lost-ACK/duplicate tests; MVP gate §15.3 | IN PROGRESS — started 2026-12-24 ([plan](docs/plans/p5-plan.md)); 2/24 (D03, D05); patches P5.1 and P5.2 complete |
| 6 | Agent API and MCP: JSON-RPC, schemas, events/cursors, idempotency, capabilities, approvals, audit, agent guide | IN PROGRESS — started 2026-12-24 ([plan](docs/plans/p6-plan.md)); 2/12 (D05, D07); patch P6.1 complete |
| 7 | Android MVP: onboarding, Invitation QR, contacts with petnames and profiles, chat, status, notifications, lifecycle, transit option, recovery | NOT STARTED |
| 8 | Private-group hardening: mesh enrollment, gossip, member sync, admin commits, removal/isolation tests, divergence recovery | NOT STARTED |
| 9 | Files and voice messages (ADR-010); profile avatars | NOT STARTED |
| 10 | Real-time calls; feasibility experiment first, then ADR-011 | NOT STARTED |
| 11 | Security hardening: threat-model review, fuzzing, crash recovery, backup/restore, revocation audits, external review | NOT STARTED |
| 12 | I2P-hosted relays and group hubs (§19), Tier B groups; the I2P routing app component; E-11/E-12 and ADR-016 ready | NOT STARTED |
| 13+ | Tier C community groups, public groups/discovery, multi-device, pure-Rust router, external signer; each needs its own spec/ADR | FUTURE; excluded from current percentage |

### Gate discipline

- Phase 1 is open (E-8 and the gate review left); do not treat it as passed. Phase 4 started before its gate by owner decision (2026-12-17).
- Phase 2 builds the core identity/storage/daemon foundation.
- Phase 3 tests MLS/Marmot over simulated transport, independently of the real router.
- Phase 4 adds real I2P Enrollment and transport integration.
- Phase 5 has the MVP acceptance gate in §15.3.
- Agent API/MCP is Phase 6 and becomes the e2e test driver from then on.
- E-11/E-12 may begin in Phase 3, but results must be ready for Phase 12/ADR-016.
- Later phases do not waive earlier security guarantees.

## How progress is measured

The unit of progress is an acceptance criterion in [`docs/PROJECT-STATUS.md`](docs/PROJECT-STATUS.md): stable ID, spec reference, status, evidence. Only COMPLETE with linked evidence counts. The README shows the criteria figure and the effort-weighted estimate from that register; both are recalculated in the same commit as any status change.

Evidence rules for experiments and tests:

- Record commit, patch series, toolchain, topology, exact commands, timestamps.
- An absence ("line X does not appear") counts only with positive proof that the checked code path ran.
- Fixtures a test plants (keys, files) are verified as used.
- Revocation is tested on an established session; "no delivery" requires the receive path to be active for the whole window.
- Raw logs go to the `ci-evidence` branch; no secrets in any log.

## Repository layout

```text
docs/spec/       Technical specification (v0.12)
docs/adr/        Architecture Decision Records
docs/plans/      Experiment matrices, results, design notes (E-1..E-6, F-4..F-9, ADR-018)
docs/            Status register, verification notes
i2pd-fork/       INIM i2pd fork: patch series, CI and stand scripts (33 stand modes)
tools/           Repository tooling (release keys)
crates/          Rust core, transport and bindings (from Phase 2)
android/         Android app (from Phase 7)
```

## Release keys

Release signing keys are generated on the owner's own machine — never in CI, an assistant session or a shared environment. See [the release-key helper](tools/gen-release-keys.sh) and specification §10.1.

```bash
tools/gen-release-keys.sh [output-dir]   # default: ~/inim-release-keys
```

Only the encrypted backup is copied to the owner's server. Keep a second encrypted copy elsewhere; never store the passphrase next to the backup.

## Contributing and status updates

For every change that implements or verifies a requirement:

1. Name the criterion IDs from `docs/PROJECT-STATUS.md`.
2. Implement and test; keep failing evidence too.
3. Update the experiment report, the register row and tallies, and this README's dashboard in the same commit.
4. Say whether the change only implements or also verifies the criterion.
5. Do not change specification scope through README or register edits.

## License

AGPL-3.0. See [LICENSE](LICENSE).

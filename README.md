# INIM

Privacy-focused, **fully anonymous**, end-to-end encrypted messenger for humans and agents. Encrypted private messengers are common; a messenger that is also truly anonymous — hiding who talks to whom — is not. INIM is the first: there is no comparable product. Android-first, built around Marmot/MLS via MDK on OpenMLS, with Nostr-compatible identity and I2P-only transport over Secret (encrypted) LeaseSets with per-client authorization.

**Technical specification (single source of truth):** [v0.11](docs/spec/I2P-Messenger-Technical-Specification-v0.11.md).

> **Current state:** early research and transport proof-of-concept. Phase 1 is active but has not passed its exit gate. E-1 is the current experiment under investigation. No production-ready messenger is claimed.

## Project dashboard

| Item | Status |
|---|---|
| Specification baseline | v0.11 \| 2026-12-03 |
| Current phase | **Phase 1 — Fork and transport proof of concept** |
| Current focus | **E-1 — Secret LeaseSet + DH authorization, two independent routers** |
| Phase 0 exit gate | **NOT SIGNED OFF** |
| Phase 1 exit gate | **OPEN** |
| E-1 | **IN PROGRESS — NOT PASSED** |
| Verified project completion | **N/A — baseline acceptance-criteria audit required** |
| Latest status audit | 2026-12-05 |

### Overall completion percentage

Do not publish a guessed percentage. First create or update `docs/PROJECT-STATUS.md` with a finite, versioned list of acceptance criteria through Phase 12. Each criterion must have a stable ID, specification reference, phase/experiment mapping, status, evidence URL, and (if complete) completion date. Avoid double-counting a requirement that appears in multiple sections.

Then publish:

- `Verified complete: X / Y criteria = Z%`
- `Implemented, verification pending: A`
- `In progress: B`
- `Blocked: C`
- `Not started: D`
- `Failed: E`

Formula: `Z = floor(100 * X / Y)`. Only evidence-backed `COMPLETE` criteria count in X. `N/A` criteria are removed from Y only with a dated audit note. Phase 13+ is open-ended and is excluded until separately specified and estimated. Never silently change Y to make the percentage rise. Until the register is audited, display `N/A`.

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

### Phase 0 — Pinning, ADRs and experiment plan

**Status: NOT SIGNED OFF.** Preparatory work exists, but the exit gate must be audited against current evidence.

- [ ] Pin MDK/OpenMLS versions and provenance; resolve candidates through ADR-001.
- [ ] Pin the Marmot MIP revision and record exact commit and compatibility review.
- [ ] Verify the i2pd 2.61.0 pin and its referenced source report/build evidence.
- [ ] Record compiler/toolchain and reproducible build inputs.
- [ ] Review ADR-001…ADR-009 skeletons; a skeleton is not a decided ADR.
- [ ] Resolve every `[TV]` item that blocks Phase 1.
- [ ] Review the Phase 1 experiment plan and evidence format.
- [ ] **Phase 0 exit review:** link evidence for all required pins, ADR skeletons and blocking `[TV]` items.

### Phase 1 — i2pd fork and transport proof of concept

**Status: IN PROGRESS — NOT PASSED.**

The goal is to prove Secret LeaseSet transport and authorization with two independent routers, then complete the remaining required experiments and the formal gate.

#### E-1 — Secret LeaseSet with DH authorization

**Status: IN PROGRESS — NOT PASSED.**  
Specification reference: [Appendix C, E-1](docs/spec/I2P-Messenger-Technical-Specification-v0.11.md#appendix-c--phase-1-experiments).

**Setup/evidence checklist**

- [ ] Two genuinely independent I2P routers; record versions and test topology.
- [ ] Positively prove the test-only key-ring preload fixture was read and used. It must not ship.
- [ ] Correlate client, server and floodfill/router logs with timestamps.
- [ ] Record source commit, patch IDs, compiler/router versions, commands and test configuration.
- [ ] Redact credentials, private keys, plaintext and other secrets.
- [ ] Pair every negative/absence criterion with positive proof the relevant code path ran.
- [ ] Record each case independently; no aggregate PASS while any required case is pending or failed.

**E-1 case register**  
The table below maps the acceptance scenarios of v0.11 Appendix C onto the 10 actual test modes implemented in `i2pd-fork/scripts/e1-run.sh` (invoked by `ci-e1-cases.sh`): case1, case1b, case2, case3, case4, case4nc, case5, case5nc, case6, case7. Status reflects repository evidence only (CI runs + `ci-evidence` branch + `docs/plans/e1-results.md` as of 2026-12-05).

| Spec case | Test mode(s) | Scenario | Status | Evidence |
|---|---|---|---|---|
| E1-C1 | case1, case1b | Correct DH client key: authorized client connects and completes exchange (incl. srv-side receipt) | COMPLETE | [CI 47060000796](https://github.com/kidulinim/inim/actions/runs/47060000796) (case1/case1b PASS) | 
| E1-C2 | case2 | Wrong DH client key: lookup fails closed | COMPLETE | [CI 47060000796](https://github.com/kidulinim/inim/actions/runs/47060000796) (case2 PASS) |
| E1-C3 | case3 | No client key: fail closed (ADR-019) | COMPLETE | [CI 47060000796](https://github.com/kidulinim/inim/actions/runs/47060000796) (case3 PASS) |
| E1-C4 | case5, case5nc | Key removed while a cached remote LeaseSet exists: cache evicted, later access fails (with negative control) | COMPLETE | [CI 47060000796](https://github.com/kidulinim/inim/actions/runs/47060000796) (case5/case5nc PASS) |
| E1-C5 | case4, case4nc | Key removed after an established two-way session: session revoked (ecies_sessions ^1to0^), no further delivery (with negative control) | COMPLETE | [CI 47060000796](https://github.com/kidulinim/inim/actions/runs/47060000796) (case4/case4nc PASS) |
| E1-C6 | case6 | Remote LeaseSet expired: core performs fresh HostLookup/re-resolution and delivery resumes | IMPLEMENTED VERIFICATION PENDING | impl commit 3971874; no full CI run with case6 verdict recorded yet |
| E1-C7 | case7 | LeaseSet without per-client DH authorization: core rejects it | IMPLEMENTED VERIFICATION PENDING | impl commit b4d56dd; no full CI run with case7 verdict recorded yet |
| E1-FIXTURE | all modes (key-ring preload via inim.test.keyring) | Test-only key-ring preload positively shown as read and used; must not ship | COMPLETE | `TestKeyRingPreload ... N entry(ies) registered` lines in run logs; symbol checks in `docs/plans/e1-results.md` |

Completion date for the COMPLETE rows: 2026-12-03 (CI job `e1`, commit `ee6d9b0e`; raw logs in the `ci-evidence` branch under `runs/ee6d9b0e.../e1/`). Negative controls (`case4nc`, `case5nc`) record the same scenario WITHOUT the removal trigger and must not evict anything — their PASS is part of the corresponding row.

Note: earlier draft of this table used abstract slots E1-C1..E1-C7 + FIXTURE without the concrete test-mode mapping; statuses were conservatively NOT VERIFIED. This revision maps every slot to the actual run modes and status values are set from concrete CI evidence above (run IDs and commits). Rows are struck through = COMPLETE per the rules; E1-C6/E1-C7 stay unstruck until their first recorded full CI pass.

**E-1 interpretation rules**

- A successful send/receive alone does not prove the intended authorization key was selected. Prove the key-ring entry was loaded and used.
- A “no delivery” result is invalid unless the receive path was active for the full observation window.
- Key removal after one-way traffic does not prove an established session was closed. E1-C5 must establish a real two-way session first.
- A cache-eviction message alone does not prove an existing ECIES-X25519 session and tag sets were closed.
- The key-ring identity is the blinded-key identity, not the daily-rotating store hash; follow Appendix A F-1.
- Validate resolved LeaseSet ECIES static public keys against the contact's `ecies_static_pub[]`; mismatch must fail closed as `peer_key_mismatch`.
- Do not infer success from missing log lines. Use exact identifiers and positive path-execution evidence.
- Never log secrets.

**E-1 test-suite inventory**

- [ ] Enumerate every real test in the current E-1 self-test scripts; preserve actual IDs/names.
- [ ] Map tests to E1-C1…E1-C7 and E1-FIXTURE.
- [ ] Separate unit/self-tests from live two-router tests.
- [ ] Include malformed-input, duplicate-event and false-positive regression tests where actually present.
- [ ] Link each passing test to its exact report and CI run.
- [ ] Mark missing tests `NOT IMPLEMENTED`; do not invent IDs.
- [ ] Confirm a full live E-1 run covers every required case on two independent routers.
- [ ] Publish a reproducible E-1 report and raw-log links.

**E-1 exit criterion:** all Appendix C E-1 behaviors are demonstrated end-to-end on two independent routers, including established-session revocation and expired-LeaseSet re-resolution; the fixture is positively verified; logs expose no secrets; and the report is reproducible. Until then E-1 is NOT PASSED.

#### Other experiments in Appendix C

Appendix C lists E-1…E-12, while §13 describes the Phase 1 experiments as E-1…E-9. Preserve this discrepancy explicitly until the specification owner resolves it. Do not silently drop E-10 or rewrite §13.

| ID | Specification scope | Status | Required output |
|---|---|---|---|
| E-2 | F-1 key ring with ≥20 remote Destinations on one session | NOT VERIFIED | Correct key selection per peer |
| E-3 | Datagram2/3 vs streaming: cold/warm latency, delivery rate, throughput, MTU | NOT VERIFIED | Measurements and ADR-002 decision |
| E-4 | Server reply to client whose LeaseSet it cannot decrypt | NOT VERIFIED | Reproducible behavior; Enrollment implications |
| E-5 | Runtime revoke: effect time, cached LeaseSet, active sessions | NOT VERIFIED | Measured timing; correct §7.9 claims if needed |
| E-6 | Maximum Encrypted LeaseSet client entries and padding | NOT VERIFIED | Measured capacity and padding behavior |
| E-7 | Router/core restart persistence of Destination and authorization | NOT VERIFIED | Evidence keys/Destination are not unexpectedly regenerated |
| E-8 | Android resource use: tunnels, transit on/off, battery | NOT VERIFIED | Measurements and chosen defaults |
| E-9 | Traffic audit | NOT VERIFIED | Evidence of allowed router links, reseed and INIM data only |
| E-10 | Datagram path reliability for ≥8 KB and fragmentation thresholds | NOT VERIFIED | MTU/fragmentation decision |
| E-11 | MDK/OpenMLS cost at 100/1,000/5,000/10,000 members on phone and desktop | NOT STARTED / NOT VERIFIED | Tree memory, Welcome size, commit timing, batching; Tier B cap/defaults |
| E-12 | I2P hub fan-out throughput/latency and hub-disappearance behavior | NOT STARTED / NOT VERIFIED | Single-hub/tree measurements; Tier B/C distribution decision |

**Scheduling note:** §13 places E-1…E-9 in Phase 1. Appendix C additionally contains E-10. E-11/E-12 may start in Phase 3 so ADR-016 is ready before Phase 12. The owner must decide whether E-10 is part of the Phase 1 exit gate.

#### Phase 1 exit gate

- [ ] ADR-002 decided from E-3 results.
- [ ] Appendix B completed with verified behavior, not source-code assumptions alone.
- [ ] Every Appendix B row has a two-router test and non-secret log evidence.
- [ ] All experiments required by the agreed interpretation of §13/Appendix C are complete.
- [ ] Fork requirements and patch series have required clean-build/test evidence.
- [ ] The E-10 scope discrepancy is explicitly resolved.
- [ ] Phase 1 gate review is signed off and linked.

**Phase 1 is not complete until every applicable gate item is evidenced.**

## Full roadmap — specification §13

The descriptions below follow §13. Phase 13+ is open-ended, not a finite numbered phase.

| Phase | Scope | Status |
|---|---|---|
| 0 | Pinning, ADRs, experiment plan; resolve blocking `[TV]` items | IN PROGRESS / NOT SIGNED OFF |
| 1 | i2pd fork and transport proof of concept; §13 says E-1…E-9, Appendix C also lists E-10 | IN PROGRESS |
| 2 | Core skeleton, identity, storage, daemon and minimal CLI: `inimd`, `inim info`, identity import/export, SQLCipher, Keystore, migrations, lock/unlock | NOT STARTED |
| 3 | MDK/Marmot over simulated transport; KeyPackage pool, 1:1/groups, Welcome/commit/application messages, persistence, atomic MLS+message transactions, CR-1…CR-4 fault tests and byte-level interoperability vectors | NOT STARTED |
| 4 | Enrollment and real I2P transport; ContactCard, Invitation, Enrollment, credential rotation, allowlist, `transport.offer`, two real routers | NOT STARTED |
| 5 | Reliability: Frames, fragmentation, outbox/inbox, ACK levels, dedup, retry, sync; restart/offline/lost-ACK/duplicate tests; MVP gate §15.3 | NOT STARTED |
| 6 | Agent API and MCP: JSON-RPC, schemas, events/cursors, idempotency, capabilities, approvals, audit, agent guide | NOT STARTED |
| 7 | Android MVP: onboarding, Invitation QR, contacts, chat, status, notifications, lifecycle, transit option, recovery | NOT STARTED |
| 8 | Private-group hardening: mesh enrollment, gossip, member sync, admin commits/failover, removal/isolation tests, fork recovery | NOT STARTED |
| 9 | Files and voice messages (ADR-010) | NOT STARTED |
| 10 | Real-time calls; feasibility experiment first, then ADR-011 | NOT STARTED |
| 11 | Security hardening: threat-model review, fuzzing, crash recovery, backup/restore, revocation audits, external review | NOT STARTED |
| 12 | I2P-hosted relays and group hubs (§19), Tier B groups; E-11/E-12 and ADR-016 ready | NOT STARTED |
| 13+ | Tier C community groups, public groups/discovery, multi-device, pure-Rust router, external signer; each needs its own spec/ADR | FUTURE; excluded from current percentage |

### Gate discipline

- Phase 1 is active; do not treat it as passed.
- Phase 2 builds the core identity/storage/daemon foundation.
- Phase 3 tests MLS/Marmot over simulated transport, independently of the real router.
- Phase 4 adds real I2P Enrollment and transport integration.
- Phase 5 has the MVP acceptance gate in §15.3.
- Agent API/MCP is Phase 6 and becomes the e2e test driver from then on.
- E-11/E-12 may begin in Phase 3, but results must be ready for Phase 12/ADR-016.
- Later phases do not waive earlier security guarantees.

## How progress is measured

The unit of progress is a **versioned acceptance criterion**, not a commit, PR, task title, test count or phase label.

Every criterion in `docs/PROJECT-STATUS.md` must have a stable ID, spec reference, short acceptance statement, phase/experiment mapping, status, evidence URL(s), completion date (if complete), and reviewer/sign-off reference where applicable.

| Status | Counts as complete? |
|---|---:|
| COMPLETE with evidence | Yes |
| IMPLEMENTED — VERIFICATION PENDING | No |
| IN PROGRESS | No |
| BLOCKED | No |
| NOT STARTED | No |
| NOT VERIFIED | No |
| FAILED | No |
| N/A, formally justified and approved | Removed from denominator with audit note |

Percentage = `floor(100 * complete criteria / all applicable finite criteria)`. Show numerator, denominator and audit date. A phase is complete only when its explicit specification gate is satisfied and evidence is linked. Do not count a requirement twice because it appears in both a phase and an experiment table.

## Evidence/report requirements

Use the existing experiment-report layout if one exists; do not create duplicate evidence directories just to match this suggestion.

```text
docs/
  PROJECT-STATUS.md
  experiments/
    E-1/
      README.md       # setup, exact commands, case map, verdict
      results.md      # concise results and measurements
      logs/           # secret-free logs or artifact links
  adr/
  spec/
```

Each experiment report should include:

1. Specification version and experiment ID.
2. Source commit SHA and patch-series IDs.
3. Router/build/toolchain versions and environment.
4. Test topology, including proof routers are independent.
5. Reproduction commands and configuration.
6. Actual test IDs, expected and observed results.
7. Timestamps, durations and measurements.
8. Raw logs/artifacts with secrets removed.
9. Failures, deviations and limitations.
10. Final verdict, reviewer/sign-off and date.

For absence checks, prove the code path ran and remained under observation for the full required interval. For revocation, prove a session existed before removal. For key fixtures, prove the fixture was loaded and used.

## Repository layout

```text
docs/spec/       Versioned technical specification (v0.11 baseline)
docs/adr/        Architecture Decision Records
docs/            Project status and experiment reports
tools/           Repository tooling
crates/          Rust core, transport and bindings (Phase 2 onward)
i2pd-fork/       INIM i2pd fork patch series (Phase 1)
android/         Android app (Phase 7 onward)
```

Update this map if the real repository tree differs.

## Release keys

Release signing keys are generated on the owner's own machine — never in CI, an assistant session or a shared environment. See [the release-key helper](tools/gen-release-keys.sh) and specification §10.1.

```bash
tools/gen-release-keys.sh [output-dir]   # default: ~/inim-release-keys
```

Only the encrypted backup is copied to the owner's server. Keep a second encrypted copy elsewhere; never store the passphrase next to the backup.

## Contributing and status updates

For every implementation/test/ADR/experiment change:

1. Identify the exact specification criterion IDs.
2. Implement and add/adjust tests.
3. Run relevant checks; preserve failing evidence.
4. Update the experiment report and canonical status register.
5. Update this README in the same PR or immediately after the evidence commit.
6. Strike through only verified acceptance criteria; add date and evidence links.
7. Recalculate the percentage from the canonical register.
8. Update the current focus and latest audit date.
9. State whether the change is implementation-only or actually satisfies an acceptance criterion.
10. Do not change specification scope through README edits.

Every status-changing PR should state criterion IDs, tests/results (including failures), evidence links, README/register updates, and any change to the completion numerator or denominator.

## License

AGPL-3.0. See [LICENSE](LICENSE).

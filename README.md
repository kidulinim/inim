# INIM

Privacy-focused, **fully anonymous**, end-to-end encrypted messenger for humans and agents. Encrypted private messengers are common; a messenger that is also truly anonymous — hiding who talks to whom — is not. INIM is the first: there is no comparable product. Android-first, built around Marmot/MLS via MDK on OpenMLS, with Nostr-compatible identity and I2P-only transport over Secret (encrypted) LeaseSets with per-client authorization.

**Technical specification (single source of truth):** [v0.11](docs/spec/I2P-Messenger-Technical-Specification-v0.11.md).

> **Current state:** research and transport proof of concept. Phase 1 is active; experiment E-1 (Secret LeaseSet with per-client DH authorization) has passed; the F-4 router allowlist (ECIES-X25519 static keys) has passed its CI run; ADR-018 (the core builds the Encrypted LeaseSet over I2CP, accepted 2026-12-07) and the F-12 router side have passed their CI run; F-8 (I2CP and the control channel on Unix sockets, no TCP listener) has passed its CI run; F-5 (events on the control channel, incl. LeaseSet verification) has passed its CI run; E-6 has passed (capacity T ≤ 82). F-9 (Datagram2/3 over I2CP with a router-side sender check, patch `0012`) is implemented, its CI run of record is pending. No production-ready messenger is claimed.

## Project dashboard

| Item | Status |
|---|---|
| Specification baseline | v0.11 |
| Current phase | **Phase 1 — i2pd fork and transport proof of concept** |
| Last milestone | **F-6 PASSED** — runtime transit policy `0016` + fixes `0017` (I2CP LeaseSet) and `0018` (logger stop), 27/27 modes in CI run [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875) ([results](docs/plans/f6-results.md)) |
| Next | **F-10** (L1): patch `0019` (embedded router), Android library `libinim_i2pd.so` and reproducible builds implemented, CI run of record pending ([design](docs/plans/f10-embedded-android.md)); **E-9** (L2); **E-3 and ADR-002** (L2); see Parallel work |
| Phase 0 exit gate | open — MDK/OpenMLS and Marmot MIP pins not final, not signed off |
| Phase 1 exit gate | open |
| **Completion** | **≈ 9 %** of the project (effort estimate); criteria register: **18 of 150 (12 %)** |
| Latest status audit | 2026-12-14 ([register](docs/PROJECT-STATUS.md)) |

**How the figure is made.** [`docs/PROJECT-STATUS.md`](docs/PROJECT-STATUS.md) lists every finite requirement of spec v0.11 through Phase 12 once (150 criteria, incl. F-12 from ADR-018) with its status and evidence. Eleven are complete: the i2pd pin, the ADR skeletons, the Phase 0 [TV] verification, fork requirements F-1, F-4, F-8, F-12 and F-11, E-1, E-2, and the ADR-018 decision (accepted). Because a criterion count treats a one-line deliverable like a whole experiment, the register also gives an effort-weighted estimate: Phase 0 about 70 % done, Phase 1 about 48 %, Phases 2–12 not started → ≈ 6 % of the total.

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

- **i2pd fork** on the pinned 2.61.0 base, eighteen patches ([details](i2pd-fork/README.md)):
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
  - `0018` logger fix — `Log::Stop ()` without a lost wakeup or a racing flush (a router refusing to start sometimes never exited); unit test `test-log-stop` ([plan](docs/plans/log-stop.md)).
- **CI** (`build-i2pd-fork`, manual dispatch): applies the series on the pinned commit, builds regular and test-hook images, runs unit tests and the stand suite (10 E-1 modes, 3 F-4 modes, 4 ADR-018 modes, 2 F-8 modes, 2 F-5 modes, E-2 `e2`, E-4 `e4`, E-6 `e6`, F-9 `dg1`, E-3 `e3`, F-6 `tr1`, `0017` `lsq1`: 28 modes); every run is recorded in the `ci-evidence` branch and checked by validators V1–V8.
- **E-1 passed** — [results](docs/plans/e1-results.md), [criteria](docs/plans/e1-test-matrix.md):

| Case | Mode(s) | Result |
|---|---|---|
| 1 Right key | case1, case1b | resolves to the server's identity; message received |
| 2 Wrong key | case2 | fails closed |
| 3 No key | case3 | fails closed (ADR-019) |
| 4 Key removed, established two-way session | case4 (+ control case4nc) | session revoked (1→0), no further delivery, re-resolve fails |
| 5 Key removed, cached LeaseSet | case5 (+ control case5nc) | cache evicted, re-resolve fails |
| 6 LeaseSet expired | case6 | sends fail with NoLeaseSet; fresh HostLookup reaches the network; delivery resumes |
| 7 LeaseSet without per-client auth | case7 | rejected |

### Next

1. **F-10 CI run of record** — jobs `build` (`test-embed` in both images), `e1` (27 modes) and `f10` (Android library, reproducible builds) on the commit with patch `0019`; then AC-P1-F10 becomes COMPLETE ([design](docs/plans/f10-embedded-android.md), [criteria](docs/plans/f10-test-matrix.md), [results](docs/plans/f10-results.md)).
2. **E-3** — Datagram2/3 vs streaming: stand mode `e3` implemented, ADR-002 **A (datagram-first) proposed**, CI run of record pending ([design](docs/plans/e3-data-plane.md), [criteria](docs/plans/e3-test-matrix.md), [results](docs/plans/e3-results.md)); ADR-002 is what the Phase 1 gate needs.
3. E-3…E-10 (Appendix C), F-10, Appendix B with verified behaviour.
4. Phase 0 leftovers: pin MDK/OpenMLS and the Marmot MIP commit (ADR-001), sign off Phase 0.

### Parallel work — what another reviewer/coder can take now

Full map, dependencies and rules: [PROJECT-STATUS.md → Parallel work](docs/PROJECT-STATUS.md#parallel-work--what-can-be-coded-independently-now).

| Lane | Can start now (independent of each other) | Must wait |
|---|---|---|
| **L1 fork** — i2pd patches, serial | F-10: patch `0019` + `build-android.sh` + `f10-repro-check.sh` implemented, CI run of record pending | whatever the queue holds after F-10 |
| **L2 stand** — experiments, parallel | E-4 done (mode `e4`, run 48239812765), E-6 done (mode `e6`, run 48338477670); E-3 (datagram vs streaming, decides ADR-002; planned: main reviewer), E-5 (revoke timing), E-7 (restart), E-9 (traffic audit), B-02 | E-10 after the owner's scope decision; E-8 after F-10's run of record and a device |
| **L3 Rust core** — `crates/`, parallel to L1/L2 | Phase 2 skeleton (`inimd`, CLI, identity, SQLCipher, Keystore, migrations, lock/unlock); MDK/OpenMLS + MIP pins (ADR-001) | Phase 3 after the pins and the Phase 2 skeleton |

Rules in short:
- L1 patches are numbered in merge order.
- An L2 branch only adds its own blocks to the shared stand files.
- L3 touches nothing under `i2pd-fork/`.
- Each branch updates only its own register rows; the later commit recomputes the tallies.

Owner decision pending: whether E-10 belongs to the Phase 1 exit gate (§13 lists E-1…E-9, Appendix C also E-10).

### Phase 1 exit gate (§13)

- [ ] ADR-002 decided from E-3
- [ ] Appendix B filled with verified behaviour (two-router test and non-secret logs per row)
- [ ] All Phase 1 experiments complete (E-1 ✔, E-2 ✔, E-3…E-9, E-10 per owner decision)
- [ ] Fork requirements built and tested with CI evidence
- [ ] Gate review signed off

## Full roadmap — specification §13

The descriptions below follow §13. Phase 13+ is open-ended, not a finite numbered phase.

| Phase | Scope | Status |
|---|---|---|
| 0 | Pinning, ADRs, experiment plan; resolve blocking `[TV]` items | IN PROGRESS — 3/6 criteria; pins open |
| 1 | i2pd fork and transport proof of concept; §13 says E-1…E-9, Appendix C also lists E-10 | IN PROGRESS — E-1, E-2, E-4, E-6, F-1, F-2, F-4, F-5, F-8, F-11, F-12, ADR-018 done (12/33 criteria); F-9 implemented |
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

The unit of progress is an acceptance criterion in [`docs/PROJECT-STATUS.md`](docs/PROJECT-STATUS.md): stable ID, spec reference, status, evidence. Only COMPLETE with linked evidence counts. The README shows the criteria figure and the effort-weighted estimate from that register; both are recalculated in the same commit as any status change.

Evidence rules for experiments and tests:

- Record commit, patch series, toolchain, topology, exact commands, timestamps.
- An absence ("line X does not appear") counts only with positive proof that the checked code path ran.
- Fixtures a test plants (keys, files) are verified as used.
- Revocation is tested on an established session; "no delivery" requires the receive path to be active for the whole window.
- Raw logs go to the `ci-evidence` branch; no secrets in any log.

## Repository layout

```text
docs/spec/       Technical specification (v0.11)
docs/adr/        Architecture Decision Records
docs/plans/      Experiment matrices, results, design notes (E-1..E-6, F-4..F-9, ADR-018)
docs/            Status register, verification notes
i2pd-fork/       INIM i2pd fork: patch series, CI and stand scripts (25 stand modes)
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

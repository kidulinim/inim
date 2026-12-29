# INIM

Privacy-focused, **fully anonymous**, end-to-end encrypted messenger for humans and agents. Encrypted private messengers are common; a messenger that is also truly anonymous — hiding who talks to whom — is not. INIM is the first: there is no comparable product. Android-first, built around Marmot/MLS via MDK on OpenMLS, with Nostr-compatible identity and I2P-only transport over Secret (encrypted) LeaseSets with per-client authorization.

**Technical specification (single source of truth):** [v0.13](docs/spec/I2P-Messenger-Technical-Specification-v0.12.md) (2026-12-28; the file keeps its name).

> **Current state (2026-12-29):** the core works end to end without a user interface. Two people, each with `inimd` and a router of its own, meet by an invitation, a public link or an npub alone and write to each other; nothing is lost or doubled when a program or a router is killed, or when the network is gone for a while. Shown between routers on a test network and on the real I2P network ([numbers](docs/plans/p4-results.md)). In a group whoever was away gets what it missed from any member, also when its author is gone. A program or an AI agent has rights of its own, contacts of its own if its owner allows that, and does what needs a yes only after it. Whoever wants it sees when a message was read; a contact with another version of the protocol and a damaged database are named, and nothing is sent on their account. Whether the router relays for others is a setting. The API for programs is described by the program itself and frozen, with a [guide for agents](docs/agent-guide.md); an AI program that speaks MCP gets INIM as tools (`inim-mcp`). Not there yet: the Android app, files, voice, calls. Not released, not audited by outsiders; no production-ready messenger is claimed.

## Project dashboard

| Item | Status |
|---|---|
| Specification | v0.13 of 2026-12-28 (streams, files, contact services, own devices); the figures below still count the criteria of v0.12 |
| Current phase | Phases 2 … 6 are done; under way: **encrypted streams**, on which files, voice messages and services will travel (Phase 9, [plan](docs/plans/e13-plan.md)); next: **Phase 7, Android** |
| Last milestone | 2026-12-29: **the MVP gate is complete** and **Phase 6 done**: an agent alone, without a person, goes from an invitation to a conversation over two real routers, while everything is killed around it (P6.6); CI run of record [52565877496](https://github.com/kidulinim/inim/actions/runs/52565877496). The same day **Phase 5 done**: relaying for others is a setting, damage is noticed while the program runs, and every failure of security is closed and seen (P5.6); CI run of record [52547555944](https://github.com/kidulinim/inim/actions/runs/52547555944). The same day: read receipts, other protocol versions, damaged databases (P5.5); version 1 of the API, frozen, and the guide for agents (P6.4); INIM as tools of an AI program, MCP (P6.5); CI run of record [52448860439](https://github.com/kidulinim/inim/actions/runs/52448860439). Before: 2026-12-28, the members of a group give each other what one of them missed (P5.4); for programs, calls that wait for a yes (P6.3a) and contacts of their own (P6.3b); a phone's router has six neighbours and takes another identity in another network (fork `0034` … `0037`); CI runs of record [52363511168](https://github.com/kidulinim/inim/actions/runs/52363511168), [52363511214](https://github.com/kidulinim/inim/actions/runs/52363511214). Before: 2026-12-26, messages at the pace of the network (P5.3), a text once and only once (P6.2a), events that outlive a restart (P6.2b), a phone's router that tells the network nothing about itself (F-14); **Phase 4 done** (2026-12-25) |
| Next | Encrypted streams between two routers, for files and services; events over MCP; the plan of Phase 7, Android. Who does what: [Under way and next](docs/PROJECT-STATUS.md#under-way-and-next) |
| Phase 0 exit gate | open — everything done but the owner's sign-off (AC-P0-06) |
| Phase 1 exit gate | open — E-8 (resource use on Android) waits for the owner's tablet, the gate review for E-8 |
| **Completion** | **≈ 53 %** of the project (effort estimate); criteria register: **118 of 160 (73 %)** |
| Latest status audit | 2026-12-29 ([register](docs/PROJECT-STATUS.md)) |

**How the figure is made.** [`docs/PROJECT-STATUS.md`](docs/PROJECT-STATUS.md) lists every finite requirement of spec v0.12 through Phase 12 once (160 criteria) with its status and evidence; only COMPLETE counts. A criterion count treats a one-line deliverable like a whole experiment, so the register also weighs each phase by its size:

| Phase | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Weight (of 107) | 2 | 12 | 6 | 10 | 11 | 8 | 6 | 12 | 8 | 6 | 8 | 8 | 10 |
| Done | 80 % | 92 % | 100 % | 100 % | 100 % | 100 % | 100 % | 3 % | 20 % | 10 % | 0 | 0 | 0 |

Phases 7 and 9 … 12, hardly begun, are 44 of the 107 units: until the Android app starts, the figure can only creep. `tools/status-check.py` compares every figure with the register.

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

## What is built

### The core (`crates/`)

- **Phase 2** — `inimd` and the `inim` command line: identity, encrypted storage (SQLCipher), lock and unlock, migrations ([design](docs/plans/p2-core-skeleton.md)).
- **Phase 3** — Marmot/MLS groups (MDK on OpenMLS) over INIM's own binding to I2P: frames, acknowledgements, crash safety, two branches of a group that come together again ([ADR-021](docs/adr/ADR-021-i2p-transport-binding.md), [results](docs/plans/p3-results.md)).
- **Phase 4** — the transport over the fork, the Encrypted LeaseSets the core builds itself, invitations, the public link, being found by npub alone, revocation, lanes; `inimd` starts and watches its own router ([plan](docs/plans/p4-plan.md), [results](docs/plans/p4-results.md)).
- **Phase 5** — "delivered" means stored at the recipient; an outbox that keeps thousands of messages for a contact who is away; waits and repeats that follow the round trip to each contact; in a group, what one missed comes from any member, and two sides that went too far apart are told and brought together; read receipts for those who want them; a contact with another protocol version and a damaged database are named, damage also while the program runs; relaying for others is set with `inim transit` and holds over every restart ([results](docs/plans/p5-results.md)).
- **Phase 6** — programs with a token and rights of their own, limits, an audit; a text sent once and only once; events that outlive a restart; calls that wait for a yes; programs with contacts of their own; version 1 of the API, described by the program itself and frozen ([what it promises](docs/api/README.md)), `inim agent`, the [guide for agents](docs/agent-guide.md), and `inim-mcp`, INIM as tools of an AI program; all of it by programs alone, over two real routers ([results](docs/plans/p6-results.md)).
- **CI** (`build-core`): the workspace's tests, the independent decoders, and the stand with real routers in four parts, one of them two `inimd` with their own routers under strace; `real-net` measures on the real I2P network.

### The router (`i2pd-fork/`, Phase 1)

- **i2pd fork** on the pinned base i2pd-hardened 3.0.0.1-hardened3 (upstream 3.0.0.1 and later corrections; before 2026-12-24: 2.61.0), twenty-seven patches ([details](i2pd-fork/README.md)). What any i2pd user needs goes into that base: of those named below `0013`, `0017`, `0018`, `0023`, `0027`, `0028`, `0030`, `0032` … `0034`, `0036` and `0038` … `0041` are there now:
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
  - `0026` no lookup of a contact by its constant identity hash; `0027` a lane's first tunnels are not built through another lane's; `0028` a message does not lie in the router until the next one comes; `0029` F-13 — `netdb.put` and `netdb.get`, the core's own LeaseSets in I2P's network database, on which finding a person by npub stands; `0030` a router that knows one floodfill and has no tunnels no longer crashes on a LeaseSet request; stand modes `nd1`, `nh1` ([design, criteria](docs/plans/f13-netdb.md));
  - `0031` F-14 — a phone's router: its RouterInfo goes to no floodfill and has no address, it connects only to routers that are none, a new identity at every start; `0032` a RouterInfo of now after hours of sleep; `0033` a Destination's next LeaseSet is there before floodfills drop the one before; stand mode `hr1` ([design, criteria](docs/plans/f14-hidden-router.md));
  - `0034` a LeaseSet is published as soon as it can be; `0035` F-14 — six neighbours only, and another identity in another network ([design, criteria](docs/plans/network-changed.md)); `0036` every I2CP session has an id of its own; `0037` a message nobody answers goes another way ([design, criteria](docs/plans/silent-path.md)); `0038` … `0040` F-15 — every reply of a session has a key of its own, and messages that overtake each other or cross a second session are not lost ([design](docs/plans/ratchet-replies.md)); `0041` the I2CP server's thread stops before its sessions are closed;
  - `0042` test-only: tunnels of a stand delay, lose and queue like those of the network ([plan](docs/plans/e13-plan.md)), compiled only with `-DINIM_TEST_HOOKS`; `0043` a broken NTCP2 handshake no longer keeps others from the same address out.
- **CI** (`build-i2pd-fork`, on every branch `l3/…` that changes the fork): applies the series on the pinned commit, builds regular and test-hook images, runs unit tests and the stand suite (10 E-1 modes, 3 F-4 modes, 4 ADR-018 modes, 2 F-8 modes, 2 F-5 modes, E-2 `e2`, E-4 `e4`, E-6 `e6`, F-9 `dg1`, E-3 `e3`, E-10 `e10`, F-6 `tr1`, `0017` `lsq1`, Appendix B `apb`, E-5 `e5`, E-7 `e7`, E-9 `e9`, F-13 `nd1`, `0026` `nh1`, F-14 `hr1`: 36 modes) in five parallel parts, under an hour per run; E-9's cold start runs in the build job ([ci-e1-parts.md](docs/plans/ci-e1-parts.md)); every run is recorded in the `ci-evidence` branch and checked by validators V1–V8.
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

### Who does what

Three experts work side by side, each in his own part of the tree; what is under
way, what waits for what, and the rules for shared files:
[PROJECT-STATUS.md → Parallel work](docs/PROJECT-STATUS.md#parallel-work--what-can-be-coded-independently-now).

### Phase 1 exit gate (§13)

- [x] ADR-002 decided from E-3 (A, datagram-first; CI run 49144302859)
- [x] Appendix B filled with verified behaviour (two-router test and non-secret logs per row) — CI run 49414963486
- [ ] All Phase 1 experiments complete (E-1 ✔, E-2 ✔, E-3 ✔, E-4 ✔, E-5 ✔, E-6 ✔, E-7 ✔, E-9 ✔, E-10 ✔; E-8 open)
- [x] Fork requirements built and tested with CI evidence (F-1 … F-12; F-13 with Phase 4; F-14 for Phase 7)
- [ ] Gate review signed off

## Full roadmap — specification §13

The descriptions below follow §13. Phase 13+ is open-ended, not a finite numbered phase.

| Phase | Scope | Status |
|---|---|---|
| 0 | Pinning, ADRs, experiment plan; resolve blocking `[TV]` items; E-0 | IN PROGRESS — 6/7 criteria; the owner's sign-off left |
| 1 | i2pd fork and transport proof of concept; experiments E-1…E-10 (E-10 by owner decision, 2026-12-14) | IN PROGRESS — 31/33 criteria; left: E-8 (Android), the gate review |
| 2 | Core skeleton, identity, storage, daemon and minimal CLI: `inimd`, `inim info`, identity import/export, SQLCipher, Keystore, migrations, lock/unlock | DONE — 7/7, verified by `build-core` run [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) |
| 3 | Marmot engine (MDK) over a simulated transport: the INIM I2P binding (ADR-021), KeyPackages, 1:1/groups, Welcome/commit/application messages, profiles, persistence with the store-of-record split, convergence and crash-injection tests, engine conformance vectors | DONE — 13/13 criteria (D01…D09, AC-T-16, AC-T-17, AC-T-22, AC-T-23; run of record 49811179607) |
| 4 | Enrollment and real I2P transport; ContactCard, Invitation and public contact link, discovery by npub, Enrollment, credential rotation, allowlist, `transport.offer`, lanes, two real routers | DONE — 23/23, verified by CI runs [51731325096](https://github.com/kidulinim/inim/actions/runs/51731325096) and [51731325288](https://github.com/kidulinim/inim/actions/runs/51731325288) ([results](docs/plans/p4-results.md)) |
| 5 | Reliability: Frames, fragmentation, outbox/inbox, ACK levels, dedup, retry, sync; restart/offline/lost-ACK/duplicate tests; MVP gate §15.3 | DONE — 24/24, verified by CI run [52547555944](https://github.com/kidulinim/inim/actions/runs/52547555944) ([results](docs/plans/p5-results.md)); the MVP gate is complete |
| 6 | Agent API and MCP: JSON-RPC, schemas, events/cursors, idempotency, capabilities, approvals, audit, agent guide | DONE — 12/12, verified by CI run [52565877496](https://github.com/kidulinim/inim/actions/runs/52565877496) ([results](docs/plans/p6-results.md)) |
| 7 | Android MVP: onboarding, Invitation QR, contacts with petnames and profiles, chat, status, notifications, lifecycle, transit option, recovery | NOT STARTED — 1/11 criteria (AC-T-21, with Phase 4); what it needs from the router is there (F-14; another network: `0034` … `0037`) |
| 8 | Private-group hardening: mesh enrollment, gossip, member sync, admin commits, removal/isolation tests, divergence recovery | NOT STARTED — 1/9 criteria (AC-T-19, with Phase 3); groups themselves are built |
| 9 | Streams, files and voice messages (ADR-026, ADR-010); profile avatars; own devices | NOT STARTED as a phase; the streams are begun: two of the five steps of E-13 are complete ([plan](docs/plans/e13-plan.md)) |
| 9b | Contact services (ADR-027, ADR-028): a contact's port, folder, terminal or web page, with rights for each | NOT STARTED; new in v0.13, not in the register yet |
| 10 | Real-time calls; feasibility experiment first, then ADR-011 | NOT STARTED |
| 11 | Security hardening: threat-model review, fuzzing, crash recovery, backup/restore, revocation audits, external review | NOT STARTED |
| 12 | I2P-hosted relays and group hubs (§19), Tier B groups; the I2P routing app component; E-11/E-12 and ADR-016 ready | NOT STARTED |
| 13+ | Tier C community groups, public groups/discovery, multi-device, pure-Rust router, external signer; each needs its own spec/ADR | FUTURE; excluded from current percentage |

### Gate discipline

- Phase 1 is open (E-8 and the gate review left); do not treat it as passed. Phase 4 started before its gate, Phases 5 and 6 before the end of Phase 4, by owner decisions (2026-12-17, 2026-12-24).
- Phase 2 builds the core identity/storage/daemon foundation.
- Phase 3 tests MLS/Marmot over simulated transport, independently of the real router.
- Phase 4 adds real I2P Enrollment and transport integration.
- Phase 5 has the MVP acceptance gate in §15.3; complete since 2026-12-29.
- Agent API/MCP is Phase 6 and becomes the e2e test driver from then on.
- E-11/E-12 may begin in Phase 3, but results must be ready for Phase 12/ADR-016.
- Later phases do not waive earlier security guarantees.

## How progress is measured

The unit of progress is an acceptance criterion in [`docs/PROJECT-STATUS.md`](docs/PROJECT-STATUS.md): stable ID, spec reference, status, evidence. Only COMPLETE with linked evidence counts. The README shows the criteria figure and the effort-weighted estimate from that register; both are recalculated in the same commit as any status change and checked with `tools/status-check.py`.

Evidence rules for experiments and tests:

- Record commit, patch series, toolchain, topology, exact commands, timestamps.
- An absence ("line X does not appear") counts only with positive proof that the checked code path ran.
- Fixtures a test plants (keys, files) are verified as used.
- Revocation is tested on an established session; "no delivery" requires the receive path to be active for the whole window.
- Raw logs go to the `ci-evidence` branch; no secrets in any log.

## Repository layout

```text
docs/spec/       Technical specification (v0.13)
docs/api/        The API of `inimd`: an OpenRPC document, and what version 1 promises
docs/adr/        Architecture Decision Records
docs/plans/      Experiment matrices, results, design notes
docs/            Status register, guide for agents, verification notes, MDK patches
i2pd-fork/       INIM i2pd fork: patch series, CI and stand scripts (36 stand modes)
tools/           Repository tooling (release keys, check of the status figures)
crates/          Rust core, transport, `inimd`, `inim`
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

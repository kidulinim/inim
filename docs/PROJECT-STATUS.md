# PROJECT-STATUS — acceptance-criteria register

**Register version:** 1 · **Spec baseline:** v0.12 · **Audit date:** 2026-12-14

This register is the source of the completion figures in the [README](../README.md).
Who can code what in parallel: [Parallel work](#parallel-work--what-can-be-coded-independently-now).
Every finite requirement of spec v0.12 through Phase 12 is listed once: §13 phase
deliverables and gates, Appendix A fork requirements, Appendix B option map,
Appendix C experiments, §15.1 required tests and the §15.3 MVP gate. Phase 13+ is
open-ended and not counted.

## Completion

| Measure | Value |
|---|---|
| Criteria complete | **40 of 154 → 25 %** (`floor(100 × 40 / 154)`) |
| Effort-weighted estimate | **≈ 17 %** ((2×0.8 + 12×0.85 + 6×1.0) / 104 = 17.1 %: Phase 0 weight 2 × done 0.8 (sign-off left), Phase 1 weight 12 × done 0.85, Phase 2 weight 6 × done 1.0; weights in the table below) |
| In progress / verification pending | 0 |
| Blocked | 0 |
| Not started / not verified | 114 (114 NOT STARTED) |

The criteria count treats a one-line deliverable and a whole experiment alike, so
it understates early, heavy work. The effort estimate weights each phase by its
expected size (relative units) and multiplies by the share done.

| Phase | Scope | Criteria complete | Weight | Done | Status |
|---|---|---|---:|---:|---|
| 0 | Pinning, ADRs, experiment plan | 6 / 7 | 2 | ~80 % | open: pins and E-0 verified — `build-core` run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254); sign-off (AC-P0-06) pending |
| 1 | i2pd fork and transport proof of concept | 27 / 33 | 12 | ~85 % | **current** — E-1, E-2, E-4, E-6, F-1, F-2, F-4, F-5, F-11, ADR-018, F-12, F-8, F-9, F-7, F-6, F-10, E-3, ADR-002, E-10, Appendix B (B-01 … B-07) done |
| 2 | Core skeleton, identity, storage, daemon, CLI | 7 / 7 | 6 | 100 % | **done** — verified by `build-core` run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) (79 tests, C1–C7 ok) |
| 3 | Marmot engine over simulated transport | 0 / 13 | 10 | 0 | not started (E-0's host contract is its seed) |
| 4 | Enrollment and real I2P transport | 0 / 17 | 8 | 0 | not started |
| 5 | Messaging reliability; MVP gate (non-Android) | 0 / 24 | 8 | 0 | not started |
| 6 | Agent API and MCP | 0 / 12 | 6 | 0 | not started |
| 7 | Android MVP | 0 / 11 | 12 | 0 | not started |
| 8 | Private groups hardening | 0 / 9 | 8 | 0 | not started |
| 9 | Files and voice messages; profile avatars | 0 / 4 | 6 | 0 | not started |
| 10 | Real-time calls | 0 / 3 | 8 | 0 | not started |
| 11 | Security hardening | 0 / 7 | 8 | 0 | not started |
| 12 | I2P relays, group hubs, Tier B | 0 / 7 | 10 | 0 | not started |
| | **Total** | **40 / 154** | **104** | **≈ 17 %** | |

Phase counts include the §15.1 tests and §15.3 MVP items mapped to that phase.

## Parallel work — what can be coded independently now

Owner request, 2026-12-07: hand independent items to other reviewers/coders
so that they do not block each other. Work is split into **lanes**. Items in
different lanes, or marked *parallel* inside a lane, can be coded at the same
time; *serial* means one at a time in that lane. Parallel coding does not
change the gates: each phase gate is still reviewed in §13 order.

### Start now

| Item | Register IDs | Lane | Depends on | Touches |
|---|---|---|---|---|
| **F-5** — events on the control channel, `leaseset_verified`, type-5 verification fix | AC-P1-F05 (+ F-2 confirmation event) | L1 fork | F-8 merged | i2pd patch `0009`, stand modes `ev1`/`ev2` — **in commit; CI run 48097667452: `ev1`/`ev2` PASS, `case5` failed on an E-1 measurement fault (srv's own verification lookup counted), fixed by test-only patch `0010` and attribution by reply path (2026-12-09); CI rerun pending** |
| **F-9** — Datagram2/3 over I2CP | AC-P1-F09 | L1 fork | — (done) | i2pd patch `0012`, stand mode `dg1` — **PASSED: unit test `test-datagram-sender` (ASan clean), mutations M1–M11 killed, local `dg1` PASS; CI run of record [48447136011](https://github.com/kidulinim/inim/actions/runs/48447136011) 25/25 PASS, V1–V8 ok** ([f9-results.md](plans/f9-results.md)) |
| **F-7** — strip unused surfaces (proxies, SAM/BOB, web console, I2PControl, UPnP, shared local destination, address book; tunnels.conf only in test images); with it the F-8 amendment (start errors stop the router, owner 2026-12-11) | AC-P1-F07 (+ AC-P1-F08 amendment) | L1 fork | F-9's run of record (done) | i2pd patches `0014` (F-7) and `0015` (F-8 amendment), unit test `test-stripped-surfaces`, `f7-build-check.sh`, `f7-surface-check.py` (build job) — **in commit; local: both images build clean, 12/12 unit tests, build and surface checks PASS, mutations M1–M7 killed, 7 stand modes PASS (case1, case4, f4allow, els1, ctl1, ev1, dg1); CI run of record [48783172815](https://github.com/kidulinim/inim/actions/runs/48783172815) 25/25 PASS, V1–V8 ok** ([design](plans/f7-surfaces.md), [criteria](plans/f7-test-matrix.md), [results](plans/f7-results.md)) |
| **F-6** — runtime transit policy over the control channel (enable, share, transit-tunnel limit; router-confirmed result; `transit` event) | AC-P1-F06 | L1 fork | **PASSED** (run of record [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875)) | i2pd patches `0016` (F-6, `tr1`), `0017` (I2CP LeaseSet queue, `lsq1`), `0018` (logger stop, `test-log-stop`); 27/27 modes PASS, V1–V8 ok ([design](plans/f6-transit-policy.md), [criteria](plans/f6-test-matrix.md), [0017](plans/i2cp-ls-update.md), [log stop](plans/log-stop.md), [results](plans/f6-results.md)) |
| **E-5** — runtime revoke: time to effect, cached LeaseSet, active sessions | AC-P1-E05 | L2 stand | F-5 in `main` (`leaseset_verified`, `session_down` give the times) | own stand mode(s) only |
| **E-2** — key ring with ≥ 20 remote Destinations | AC-P1-E02 | L2 stand | F-8 merged (keys set over the control channel) | own stand mode(s) only — **done: mode `e2`, COMPLETE (CI run 47915914631)** |
| **E-4** — server reply to a client whose LeaseSet it cannot decrypt | AC-P1-E04 | L2 stand | — | mode `e4` — **done: COMPLETE (CI run [48239812765](https://github.com/kidulinim/inim/actions/runs/48239812765), 23/23); no router change needed** |
| **E-6** — Encrypted LeaseSet capacity and padding | AC-P1-E06 | L2 stand | — (`e1-keyhelper build-els` with N entries) | own stand mode(s) only — **taken: branch `l2/e6-capacity`, mode `e6`; the router findings go to L1 as a proposal patch, branch `l1/e6-limits-proposal`** |
| **E-7** — restart persistence of Destination and authorization | AC-P1-E07 | L2 stand | F-8 merged | own stand mode(s) only |
| **Appendix B** — rows B-01 … B-07 verified on two routers; B-01/B-03 enforced by the fork (owner, 2026-12-14: fix in the fork; B-04/B-05/B-07 tested, not N/A) | AC-P1-B01 … B07 | L1 fork + L2 stand | — | patch `0020`, stand mode `apb`, unit test `test-i2cp-session-options` — **done: mode `apb`, patch `0020`, run [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486)** ([design](plans/appendix-b.md), [criteria](plans/appendix-b-test-matrix.md), [results](plans/appendix-b-results.md)) |
| **E-10** — datagram size, fragmentation thresholds, frame size (MTU) | AC-P1-E10 | L2 stand | owner, 2026-12-14: in the Phase 1 gate (AC-P1-G03) | own stand mode only — done: mode `e10`, run [49229625256](https://github.com/kidulinim/inim/actions/runs/49229625256), frame size 6571 B ([design](plans/e10-datagram-size.md), [criteria](plans/e10-test-matrix.md), [results](plans/e10-results.md)) |
| **E-3** — datagram vs streaming, then ADR-002 | AC-P1-E03, AC-P1-G01 | L2 stand | F-9's run of record (done: [48447136011](https://github.com/kidulinim/inim/actions/runs/48447136011)); the `dg1` probe builds Datagram2/3 | done: mode `e3`, run [49144302859](https://github.com/kidulinim/inim/actions/runs/49144302859), 28/28 PASS, ADR-002 decided A (datagram-first) ([results](plans/e3-results.md)) |
| **E-9** — traffic audit, incl. interop with stock i2pd routers (owner, 2026-12-07) | AC-P1-E09 | L2 stand | F-7's run of record (done: [48783172815](https://github.com/kidulinim/inim/actions/runs/48783172815)) | own stand mode(s) only |
| **Phase 2** — core skeleton: `inimd`, `inim info`, identity import/export, SQLCipher, Keystore, migrations, lock/unlock | AC-P2-D01…D07 | L3 core | — (no router needed) | `crates/` only, own CI workflow; serial inside the lane (one skeleton) — **taken: branch `l3/phase2-core-skeleton`; implemented, 65 Phase 2 tests local PASS (two databases with HKDF keys since 2026-12-14, K9), mutations M1–M9, M11 killed; workflow `build-core`, verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) (79 tests, C1–C7 ok)** ([design](plans/p2-core-skeleton.md), [criteria](plans/p2-test-matrix.md)) |
| **MDK/OpenMLS and MIP pins** (ADR-001 pinning check: build + tests) | AC-P0-01, AC-P0-02 | L3 core | — | `DEPENDENCIES.md`, ADR-001, a pin test under `crates/` — **owner: Path 2 (MDK `v0.23.0`, 2026-12-13); E-0 implemented in `crates/inim-mls`, 13 rows local PASS 2026-12-14 (engine over an INIM transport stand-in, crash and SIGKILL safety, no Nostr routing, Welcome sizes); ADR-001/004/007 accepted, ADR-021 drafted; `build-core` CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) done** ([review](plans/p0-pins.md), [E-0 criteria](plans/e0-test-matrix.md), [results](plans/e0-results.md)) |
| **Phase 3** — Marmot over simulated transport (the INIM binding, ADR-021); E-11 | AC-P3-D01…D09, E-11 | L3 core | E-10 done: frame size 6571 B (ADR-021 item 2) | `crates/` only, own CI workflow |

### Waits for another item

| Item | Register IDs | Waits for |
|---|---|---|
| E-8 — Android resource use | AC-P1-E08 | a device (F-10's run of record done: [49121345409](https://github.com/kidulinim/inim/actions/runs/49121345409)) |
| Phase 4 and later | — | Phase 3; Phase 4 also needs F-5 and the Phase 1 gate |
| Owner decision — Phase 0 sign-off | AC-P0-06 | owner (no code) |

### Lanes and rules for shared files

- **L1 fork** (`i2pd-fork/patches/`, i2pd sources): **serial**, one patch in
  flight. The patch number is assigned in merge order. A patch that lands
  second is renumbered, rebased and its CI run repeated.
- **L2 stand** (`i2pd-fork/scripts/`, `docs/plans/eN-*`): *parallel* across
  experiments. Each experiment has its own matrix and results files
  (`docs/plans/eN-test-matrix.md`, `eN-results.md`), and its own mode block.
  In the shared files (`e1-run.sh`, `e1-probe.py`, `e1-lib.sh`,
  `ci-e1-cases.sh`, `ci-evidence.sh`, the workflow) a branch only **adds** its
  own block or list entry (`CASES`, the V8 list and markers, a `case` branch);
  it does not edit other modes' blocks. A change to shared stand behaviour
  (as `i2cp.tcp` in F-8) goes through the main reviewer.
- **L3 core** (`crates/`, its own CI workflow): *parallel* to L1/L2; touches
  nothing under `i2pd-fork/`. Any INIM-own CBOR uses the ADR-003 profile
  (vectors: `i2pd-fork/scripts/inimctl.py --selftest`, `tests/test-cbor`).
- **Register and README:** a branch changes only its own rows. The tallies,
  the Total row and the README dashboard are recomputed by whichever commit
  lands later, after rebasing. `main` history is never rewritten; rebase the
  branch, not `main`.
- **Evidence:** the CI run of record is on the commit that is in `main`. If
  `main` moved under an L1/L2 branch after its green run, rebase and rerun.
  An L3 branch reruns only its own workflow.
- **Criteria** go into the item's matrix before its first run, as always.

## Rules

- Status values: COMPLETE · IMPLEMENTED — VERIFICATION PENDING · IN PROGRESS ·
  BLOCKED · NOT VERIFIED · NOT STARTED · FAILED · N/A. Only COMPLETE counts.
- COMPLETE requires linked, inspectable evidence (CI run, `ci-evidence` record,
  report in `docs/`). No inferred passes.
- A requirement that appears in two places (for example E-2 and the §15.1
  "Key ring with N peers" test) is one criterion.
- N/A removes a criterion from the denominator only with the owner's approval,
  recorded in the audit log. The denominator never shrinks to raise the figure.
- Router-level proof (E-1) does not complete a product-level §15.1 test; those
  are verified through the Rust core in Phases 3–8.
- **Keep this file current:** every change that moves a criterion updates the
  row, the tallies above and the README dashboard in the same commit.

## Register

### Phase 0 — pinning, ADRs, experiment plan

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P0-01 | §13 P0, §4 | MDK / OpenMLS versions pinned with provenance (ADR-001) | **COMPLETE** | owner chose Path 2 (2026-12-13): MDK tag `v0.23.0` = `64d29df9`, OpenMLS `d8f4c85c`, MDK's `[patch.crates-io]` mirrored, one `nostr` (`4904ffb8`), toolchain 1.97.1 — [DEPENDENCIES.md](../DEPENDENCIES.md), ADR-001 accepted; E-0 ([criteria](plans/e0-test-matrix.md), [results](plans/e0-results.md)): 13 rows local PASS 2026-12-14 (E0-1 checks the lockfile sources); verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) (`build-core`) |
| AC-P0-02 | §13 P0 | Marmot specification revision pinned (commit) with compatibility review | **COMPLETE** | Path 2: Marmot spec **v2** read at `487afcd1` (last spec commit before the MDK tag; MDK names no spec commit, so a reading base) — [p0-pins.md](plans/p0-pins.md) §3/§7, ADR-001; compatibility checked by behaviour in E-0 (account identity proofs, default components `0x0001/0x8001/0x8003/0x800c`, never `0x8004`); verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) (`build-core`) |
| AC-P0-03 | §13 P0, App. A F-10 | i2pd base pinned and verified | **COMPLETE** | [UPSTREAM.md](../i2pd-fork/UPSTREAM.md); CI builds on the pinned commit; 2.61.0 = 635b013a |
| AC-P0-04 | §13 P0, App. D | ADR-001…009 skeletons written | **COMPLETE** | [docs/adr](adr/); all drafts present; ADR-019 accepted |
| AC-P0-05 | §13 P0 | [TV] items blocking Phase 1 resolved | **COMPLETE** | [i2pd-2.61.0-phase0.md](verification/i2pd-2.61.0-phase0.md); source-level; F-9 over I2CP stays experiment work (E-3) |
| AC-P0-06 | §13 P0 | Phase 0 exit review signed off | NOT STARTED | needs AC-P0-01/02/07 |
| AC-P0-07 | §13 P0, App. C E-0 | E-0: the MDK engine over an INIM transport stand-in without any Nostr transport crate (1:1, group, concurrent commits, crash safety, no relay list, Welcome sizes) | **COMPLETE** | [criteria](plans/e0-test-matrix.md) (fixed before the first run, `5022b3a`), [results](plans/e0-results.md): 13/13 local PASS 2026-12-14 (`crates/inim-mls`); verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) (`build-core`) |

### Phase 1 — fork requirements (Appendix A)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P1-F01 | App. A F-1 | Key ring per remote Destination keyed by blinded ident; no legacy mode; removal evicts cache and revokes sessions | **COMPLETE** | patch 0001; unit test `test-keyring-revocation`; [e1-results.md](plans/e1-results.md); CI `e1` (see e1-results.md, Evidence of record). Run-time add/remove through the control channel: patch 0008, stand `ctl1` (F-8) |
| AC-P1-F02 | App. A F-2, ADR-018 | Fork part (ADR-018): an unsolicited CreateLeaseSet2 is accepted as a republish; confirmation event `leaseset_verified` (F-5). The client-entry list itself is built by the core (Phase 4) | **COMPLETE** | republish: patch 0007, `test-i2cp-els` I5, stand `elsrevoke` (CI [47778299808](https://github.com/kidulinim/inim/actions/runs/47778299808), 17/17 modes PASS, [adr018-results.md](plans/adr018-results.md)); confirmation event `leaseset_verified`: patch 0009, `test-events` E3, stand `ev1` ([f5-results.md](plans/f5-results.md)); COMPLETE with the F-5 CI run of record |
| AC-P1-F03 | App. A F-3, ADR-018 | Client-list padding in size buckets — done by the core (ADR-018, C-2); the fork accepts any count up to the format limit | NOT STARTED | core requirement, Phase 4; bucket sizes from E-6 |
| AC-P1-F04 | App. A F-4 | Allowlist by ECIES static keys in the New Session handler; zero-key drop; revoke closes sessions | **COMPLETE** | run-time control through the control channel: patch 0008, stand `ctl2` (F-8); patches 0004 (F-4), 0005 (test hook); unit test `test-allowlist`; [f4-results.md](plans/f4-results.md); criteria [f4-test-matrix.md](plans/f4-test-matrix.md); CI run [47668564077](https://github.com/kidulinim/inim/actions/runs/47668564077) on `19c2cac7`: U1–U9 in both builds, 13/13 stand modes PASS (3 F-4 + 10 E-1 regression), V1–V8 ok; evidence `runs/19c2cac725d8b4b62ece67f4f3cd6919e2883c05/e1/47668564077-1/`. I2CP sessions: the options were read only by `ClientDestination` (ADR-018, fact 5); patch 0006 reads them in `LeaseSetDestination`, stand `elsdeny` (CI [47778299808](https://github.com/kidulinim/inim/actions/runs/47778299808), `runs/6789e52891d6cf27757177ec350d907ee7a89cde/e1/47778299808-1/`) |
| AC-P1-F05 | App. A F-5 | Events over the control channel (CBOR) | **COMPLETE** | patch 0009: `ready`, `leaseset_published`, `leaseset_verified` / `leaseset_verify_failed`, `session_up` / `session_down`, `drops`; `subscribe` / `unsubscribe`; type-5 publish verification compares the floodfill's copy (ADR-018 fact 6). Unit test `test-events` (E1–E6), mutations M1–M7 killed; stand `ev1`, `ev2` PASS locally ([f5-results.md](plans/f5-results.md)); criteria [f5-test-matrix.md](plans/f5-test-matrix.md); CI run of record [48239812765](https://github.com/kidulinim/inim/actions/runs/48239812765) |
| AC-P1-F06 | App. A F-6 | Runtime transit policy | **COMPLETE** | patch 0016 ([design](plans/f6-transit-policy.md), [criteria](plans/f6-test-matrix.md), [results](plans/f6-results.md)): `transit.get`, `transit.set` (router-confirmed result), `router.subscribe`, `transit` event; unit test `test-transit` T1–T9 both images, stand mode `tr1` local PASS and in CI run 48940194123; that run was red (`e6`, upstream I2CP race, fixed by patch `0017`, [plan](plans/i2cp-ls-update.md)); third run red in the build job (logger stop race, fixed by patch `0018`, [plan](plans/log-stop.md)); run of record [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875) (27/27 modes, V1–V8 ok, 18 patches): `tr1`, `lsq1`, `e6` all PASSED |
| AC-P1-F07 | App. A F-7 | Strip unused surfaces (proxies, SAM/BOB, address-book subscriptions, web console) | COMPLETE | patch 0014 ([design](plans/f7-surfaces.md), [criteria](plans/f7-test-matrix.md), [results](plans/f7-results.md)); local PASS; CI run of record [48783172815](https://github.com/kidulinim/inim/actions/runs/48783172815) 25/25 PASS, V1–V8 ok, 15 patches, 12 unit tests both images, f7-surface-check 99/96 checks `runs/6a41ab3b296cbea584f3157e5f1556a8b0d6193a/e1/48783172815-1/` |
| AC-P1-F08 | App. A F-8 | I2CP and control channel over Unix socket / pipe, no TCP listener | **COMPLETE** | patch 0008; unit tests `test-cbor` (K1–K9), `test-control` (C1–C9), `test-i2cp-unix` (U1–U6), mutations M1–M7 killed; stand `ctl1`, `ctl2` ([f8-results.md](plans/f8-results.md), incl. the pre-push check); criteria [f8-test-matrix.md](plans/f8-test-matrix.md); CI [47875968196](https://github.com/kidulinim/inim/actions/runs/47875968196) 19/19 modes PASS, `runs/4d4732682fed3596b6f2a10b594064703e708445/e1/47875968196-1/` Amended by patch 0015 (owner decision 2026-12-11, ADR-008): start errors stop the router; criteria U7, U8, D1–D8 ([f8-test-matrix.md](plans/f8-test-matrix.md)); verified by the F-7 run of record [48783172815](https://github.com/kidulinim/inim/actions/runs/48783172815). |
| AC-P1-F09 | App. A F-9 | Datagram2/3 over I2CP | COMPLETE | [TV] closed as present: protocols 19/20 pass through; `inim.requireDatagramSender`, payload limit; `test-datagram-sender` (ASan clean, M1–M11 killed), local `dg1` PASS; CI run of record [48447136011](https://github.com/kidulinim/inim/actions/runs/48447136011) 25/25 PASS, V1–V8 ok ([f9-results.md](plans/f9-results.md)) |
| AC-P1-F10 | App. A F-10 | Reproducible builds, Android JNI target, pinned base, rebased series | **COMPLETE** | pinned base + series + CI done earlier; fork patch `0019` (embedded router: C API `daemon/InimEmbed.h`, `i2cp.embedded`, `inim.control.embedded`, no exit on option errors, `-ffile-prefix-map`), `build-android.sh` (`libinim_i2pd.so` arm64-v8a, API 26, NDK 29.0.14206865, OpenSSL 3.5.10, Boost 1.89.0; only the C API exported; "JNI" read as native library, ADR-008), `f10-repro-check.sh`, CI job `f10` (V9, V10) ([design](plans/f10-embedded-android.md), [criteria](plans/f10-test-matrix.md), [results](plans/f10-results.md)); local: `test-embed` 73 checks both images, M1–M8 killed, A1–A8 OK, R1–R3 identical, stand modes `case1`, `ctl1`, `els1`, `dg1`, `lsq1`, `tr1` PASS; verified by CI run of record [49121345409](https://github.com/kidulinim/inim/actions/runs/49121345409) (jobs `build`, `e1`, `f10`; 27/27 PASS, V1–V10 ok) |
| AC-P1-F11 | App. A F-11 | I2CP lookup of blinded (b33) destinations with the session key ring; re-resolution after expiry | **COMPLETE** | patch 0002; [e1-results.md](plans/e1-results.md); CI `e1` (see e1-results.md, Evidence of record) |
| AC-P1-F12 | ADR-018 (spec v0.12 proposed) | I2CP ingestion of a client-built Encrypted LS2 with per-client DH auth: outer signature, blinded key of the identity for the published day, expiry within that day, inner layer read with the self entry, inner LS2 of this identity listing the session key; store hash of that day; refused otherwise; not-newer refused; `inim.requireClientAuthLeaseSet` | **COMPLETE** | patch 0007; `test-i2cp-els` L1–L10, I1–I5, mutations M1–M7 killed; stand `els1`, `els2`, `elsdeny`, `elsrevoke` PASS ([adr018-results.md](plans/adr018-results.md)); criteria [adr018-test-matrix.md](plans/adr018-test-matrix.md); CI [47778299808](https://github.com/kidulinim/inim/actions/runs/47778299808) 17/17 modes PASS, `runs/6789e52891d6cf27757177ec350d907ee7a89cde/e1/47778299808-1/` |

### Phase 1 — experiments (Appendix C)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P1-E01 | App. C E-1 | Secret LeaseSet + DH auth, two routers: right/wrong/no key, removal (cache, established session), expiry re-resolve, no-auth LS rejected | **COMPLETE** | [e1-results.md](plans/e1-results.md); CI `e1` [run 47624809544](https://github.com/kidulinim/inim/actions/runs/47624809544) (10/10 modes PASS, V1–V8 ok, 2026-12-06); `ci-evidence` `runs/e8ada067a3a82451e5753a2e6f9de32d414d972c/e1/47624809544-1/`; 10 modes |
| AC-P1-E02 | App. C E-2 | Key ring with ≥ 20 remote Destinations: correct key per peer (= §15.1 'Key ring with N peers') | **COMPLETE** | [e2-results.md](plans/e2-results.md); stand mode `e2`: one client session, 24 credentials, 25 owner sessions; cross-use traps (swap, removal, unkeyed peer); mutation check; CI `e1` [run 47915914631](https://github.com/kidulinim/inim/actions/runs/47915914631) (20/20 modes PASS, V1–V8 ok, 2026-12-07); `ci-evidence` `runs/594bd82602b8f050646cf819ed91956ffc8aeaa1/e1/47915914631-1/`; criteria [e2-test-matrix.md](plans/e2-test-matrix.md) |
| AC-P1-E03 | App. C E-3 | Datagram2/3 vs streaming measurements | **COMPLETE** | stand mode `e3` ([design](plans/e3-data-plane.md), [criteria](plans/e3-test-matrix.md), [results](plans/e3-results.md)); rows 0–7 OK in every local run and in the CI run of record [49144302859](https://github.com/kidulinim/inim/actions/runs/49144302859) (28/28 PASS) |
| AC-P1-E04 | App. C E-4 | Server reply to a client whose LeaseSet it cannot decrypt | **COMPLETE** | stand mode `e4`: owner sessions on srv and cli, the server holds no credential for the client. Answer: yes, by identity, from the client's LeaseSet bundled in its own message, until that LeaseSet expires (then MessageStatus 21 NoLeaseSet); the client's next message restores it; b33 never resolvable for the server. local PASS ([e4-results.md](plans/e4-results.md)); criteria [e4-test-matrix.md](plans/e4-test-matrix.md); CI run [48239812765](https://github.com/kidulinim/inim/actions/runs/48239812765) 23/23 modes PASS, `runs/a43b8ef536bf89703a814a845c966fc5bce86913/e1/48239812765-1/` |
| AC-P1-E05 | App. C E-5 | Runtime revoke: time to effect, cached LeaseSet, active sessions | NOT STARTED |  |
| AC-P1-E06 | App. C E-6 | Encrypted LeaseSet capacity and padding | **COMPLETE** | stand mode `e6`: srv's owner session republishes with T = 4, 16, 32, 64, 82 (client entries + leases); every version flooded to both floodfills and resolved on cli with a credential only that version lists. Capacity: LS = 711 + 40·T bytes; **T ≤ 82** on the pinned fork (3991 bytes), T ≤ 83 with the L1 proposal; contacts per Destination = T − 1 − leases. Padding proposal for F-3: total T in buckets {16, 32, 64, 82}. Two router memory-safety findings (L1 proposal). local PASS ([e6-results.md](plans/e6-results.md)); criteria [e6-test-matrix.md](plans/e6-test-matrix.md); CI run [48338477670](https://github.com/kidulinim/inim/actions/runs/48338477670) 24/24 modes PASS, `runs/28e0354f8cad5af66224b4a3e82b93bcfcf88da5/e1/48338477670-1/e6-20261209T173008Z/` |
| AC-P1-E07 | App. C E-7 | Router/core restart persistence of Destination and authorization | NOT STARTED |  |
| AC-P1-E08 | App. C E-8 | Android resource use; defaults chosen | NOT STARTED |  |
| AC-P1-E09 | App. C E-9 | Traffic audit: only router links, reseed, INIM data (= §15.1 'Traffic audit') | NOT STARTED |  |
| AC-P1-E10 | App. C E-10 | Datagram ≥ 8 KB reliability; MTU fixed | **COMPLETE** | stand mode `e10` ([design](plans/e10-datagram-size.md), [criteria](plans/e10-test-matrix.md), [results](plans/e10-results.md)); verified by CI run of record [49229625256](https://github.com/kidulinim/inim/actions/runs/49229625256), frame size 6571 B |

### Phase 1 — Appendix B option map

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P1-B01 | App. B | `i2cp.leaseSetType=5` mandatory; sessions without it rejected | **COMPLETE** | patch `0020` and stand mode `apb` ([criteria](plans/appendix-b-test-matrix.md), [results](plans/appendix-b-results.md)); a session that can publish without `inim.requireClientAuthLeaseSet=true` or with another type is refused at creation, a reconfigure cannot make it public (`apb` rows 1–3); before: used by srv in E-1, F-12 (patch 0007), CI run [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486) |
| AC-P1-B02 | App. B | `i2cp.leaseSetEncType` (ECIES-X25519 default) | **COMPLETE** | patch `0020` and stand mode `apb` ([criteria](plans/appendix-b-test-matrix.md), [results](plans/appendix-b-results.md)); an Encrypted LS2 without the session's X25519 key, or with another, refused; datagrams both ways (`apb` rows 4, 11), CI run [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486) |
| AC-P1-B03 | App. B | `i2cp.leaseSetAuthType=1` (DH) mandatory | **COMPLETE** | patch `0020` and stand mode `apb` ([criteria](plans/appendix-b-test-matrix.md), [results](plans/appendix-b-results.md)); sessions asking for another auth type refused; LeaseSets without client auth or with PSK refused, also PSK with the session's own key (patch 0020) (`apb` rows 1, 5); before: case 7, F-12, CI run [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486) |
| AC-P1-B04 | App. B | `i2cp.leaseSetClient.dh.nnn`: runtime update, republish timing, slot reuse | **COMPLETE** | patch `0020` and stand mode `apb` ([criteria](plans/appendix-b-test-matrix.md), [results](plans/appendix-b-results.md)); not read for I2CP sessions (ADR-018: the core builds the list): the option names C, the LeaseSet does not, C cannot read it (`apb` row 6); owner 2026-12-14: tested, not N/A, CI run [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486) |
| AC-P1-B05 | App. B | `i2cp.leaseSetClient.psk.nnn` not used | **COMPLETE** | patch `0020` and stand mode `apb` ([criteria](plans/appendix-b-test-matrix.md), [results](plans/appendix-b-results.md)); the option changes nothing (`apb` row 7), PSK LeaseSets refused (row 5); owner 2026-12-14: tested, not N/A, CI run [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486) |
| AC-P1-B06 | App. B | `i2cp.leaseSetPrivKey` rejected by the fork | **COMPLETE** | patch `0020` and stand mode `apb` ([criteria](plans/appendix-b-test-matrix.md), [results](plans/appendix-b-results.md)); patch 0002: refused at creation on the owner side (srv) and the client side (cli) (`apb` row 8), CI run [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486) |
| AC-P1-B07 | App. B | `i2cp.leaseSetSecret` | **COMPLETE** | patch `0020` and stand mode `apb` ([criteria](plans/appendix-b-test-matrix.md), [results](plans/appendix-b-results.md)); absent in the 2.61.0 sources ([i2pd-2.61.0-phase0.md](verification/i2pd-2.61.0-phase0.md)); a session that sets it is published under the store hash without a secret (`apb` row 9); owner 2026-12-14: tested, not N/A, CI run [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486) |

### Phase 1 — decisions and gate

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P1-G01 | §13 P1 gate, App. D | ADR-002 decided from E-3 | **COMPLETE** | [ADR-002](adr/ADR-002-data-plane.md): A (datagram-first; Datagram3 with the F-9 sender check, Datagram2 for the retry) proposed from E-3's local runs; decided — A (datagram-first) — with E-3's CI run of record [49144302859](https://github.com/kidulinim/inim/actions/runs/49144302859) (decision rule D1–D3 in the [matrix](plans/e3-test-matrix.md)) |
| AC-P1-G02 | App. A F-2/F-3, App. D | ADR-018 decided (Encrypted LeaseSet built by the core over I2CP vs embedded ClientDestination) | **COMPLETE** | [ADR-018](adr/ADR-018-encrypted-leaseset-construction.md): Option A (core builds over I2CP), Status: accepted (2026-12-07, owner) -- Option A; criteria [adr018-test-matrix.md](plans/adr018-test-matrix.md); [adr018-results.md](plans/adr018-results.md); CI [47778299808](https://github.com/kidulinim/inim/actions/runs/47778299808) 17/17 modes PASS |
| AC-P1-G03 | App. C / §13 | E-10 scope in the Phase 1 gate decided by the owner | **COMPLETE** | owner, 2026-12-14: E-10 belongs to the Phase 1 exit gate (audit log 2026-12-14; spec v0.12 §13, Appendix E) |
| AC-P1-G04 | §13 P1 gate | Phase 1 gate review signed off | NOT STARTED |  |

### Phase 2 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P2-D01 | §13 P2 | `inimd` daemon | **COMPLETE** | `crates/inimd`: flock ownership (2nd owner exit 3), same-uid socket 0600 + owner token, JSON-RPC 2.0 JSON-Lines, unattended unlock, idle lock, SIGTERM; tests D1–D7 ([criteria](plans/p2-test-matrix.md)); local PASS 2026-12-13; verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) (`build-core`, 79 tests, C1–C7 ok) |
| AC-P2-D02 | §13 P2 | `inim info` | **COMPLETE** | `crates/inim-cli` (`inim info`, text and `--format json`): app, profile, state, unlock mode (§9.3), identity, storage, transport, transit, groups; tests C14, E1; local PASS; verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) |
| AC-P2-D03 | §13 P2 | Identity import/export (incl. nsec import) | **COMPLETE** | generate / import (`nsec1`, linkability warning) / export (confirm + audit), npub never changes; tests C1–C3, C9, E1, E2, I1–I5; local PASS; verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) |
| AC-P2-D04 | §13 P2 | SQLCipher database | **COMPLETE** | rusqlite 0.41 with MDK's SQLCipher 4.20.0 patch, raw key, verify on load (`cipher_integrity_check`); two databases per profile (INIM, engine) with HKDF keys (ADR-007 D); tests S1–S4, C12, K9; local PASS; verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) |
| AC-P2-D05 | §13 P2 | Keystore abstraction | **COMPLETE** | protectors passphrase (Argon2id) / keyfile / fd / platform (`PlatformKeystore` trait; Android Keystore in Phase 7); tests K1–K9, C6–C8; local PASS; verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) |
| AC-P2-D06 | §13 P2 | Migrations | **COMPLETE** | `schema_migrations`, one transaction per migration, checksums, no downgrade; tests G1–G8, S4; local PASS; verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) |
| AC-P2-D07 | §13 P2 | Lock/unlock | **COMPLETE** | explicit lock, idle lock, throttled unlock, unattended modes; tests C4, C5, C10, D3–D5, E3; local PASS; verified by CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) |

### Phase 3 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P3-D01 | §13 P3 | INIM I2P binding (ADR-021) over an in-process transport | NOT STARTED |  |
| AC-P3-D02 | §13 P3 | KeyPackages | NOT STARTED |  |
| AC-P3-D03 | §13 P3 | 1:1 and group creation | NOT STARTED |  |
| AC-P3-D04 | §13 P3 | Welcome / commit / application messages | NOT STARTED |  |
| AC-P3-D05 | §13 P3 | Persistence with the store-of-record split (ADR-007 D) | NOT STARTED |  |
| AC-P3-D06 | §13 P3 | Crash injection around send, ingest and ACK (= §15.1 "Engine crash safety") | NOT STARTED |  |
| AC-P3-D07 | §13 P3 | Convergence under injected delay/duplication/partition | NOT STARTED |  |
| AC-P3-D08 | §13 P3 | Byte-level vectors against the engine's conformance vectors | NOT STARTED |  |
| AC-P3-D09 | §13 P3, §5.4, §15.1 | Profiles (kind-0 events: newest valid kept, tampered/older/oversize ignored, URL fields dropped, names untrusted, petname wins) (= §15.1 "Profiles") | NOT STARTED |  |

### Phase 4 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P4-D01 | §13 P4 | ContactCard | NOT STARTED |  |
| AC-P4-D02 | §13 P4 | Invitation | NOT STARTED |  |
| AC-P4-D03 | §13 P4 | Enrollment | NOT STARTED |  |
| AC-P4-D04 | §13 P4 | Credential rotation | NOT STARTED |  |
| AC-P4-D05 | §13 P4 | Allowlist (core side) | NOT STARTED |  |
| AC-P4-D06 | §13 P4 | `transport.offer` | NOT STARTED |  |
| AC-P4-D07 | §13 P4 | Two real routers end-to-end | NOT STARTED |  |

### Phase 5 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P5-D01 | §13 P5 | Frames | NOT STARTED |  |
| AC-P5-D02 | §13 P5 | Fragmentation | NOT STARTED |  |
| AC-P5-D03 | §13 P5 | Outbox / inbox | NOT STARTED |  |
| AC-P5-D04 | §13 P5 | ACK levels | NOT STARTED |  |
| AC-P5-D05 | §13 P5 | Deduplication | NOT STARTED |  |
| AC-P5-D06 | §13 P5 | Retry | NOT STARTED |  |
| AC-P5-D07 | §13 P5 | Sync | NOT STARTED |  |
| AC-P5-D08 | §13 P5 | Restart / offline / lost-ACK / duplicate tests | NOT STARTED |  |

### Phase 6 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P6-D01 | §13 P6 | JSON-RPC | NOT STARTED |  |
| AC-P6-D02 | §13 P6 | Schema | NOT STARTED |  |
| AC-P6-D03 | §13 P6 | Events / cursors | NOT STARTED |  |
| AC-P6-D04 | §13 P6 | Idempotency | NOT STARTED |  |
| AC-P6-D05 | §13 P6 | Capabilities | NOT STARTED |  |
| AC-P6-D06 | §13 P6 | Approvals | NOT STARTED |  |
| AC-P6-D07 | §13 P6 | Audit | NOT STARTED |  |
| AC-P6-D08 | §13 P6 | Agent guide | NOT STARTED |  |
| AC-P6-D09 | §13 P6 | MCP server | NOT STARTED |  |

### Phase 7 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P7-D01 | §13 P7 | Onboarding | NOT STARTED |  |
| AC-P7-D02 | §13 P7 | Invitation QR | NOT STARTED |  |
| AC-P7-D03 | §13 P7 | Contacts with petnames and profiles | NOT STARTED |  |
| AC-P7-D04 | §13 P7 | Chat | NOT STARTED |  |
| AC-P7-D05 | §13 P7 | Status | NOT STARTED |  |
| AC-P7-D06 | §13 P7 | Notifications | NOT STARTED |  |
| AC-P7-D07 | §13 P7 | Lifecycle | NOT STARTED |  |
| AC-P7-D08 | §13 P7 | Transit option | NOT STARTED |  |
| AC-P7-D09 | §13 P7 | Recovery | NOT STARTED |  |

### Phase 8 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P8-D01 | §13 P8 | Mesh enrollment | NOT STARTED |  |
| AC-P8-D02 | §13 P8 | Gossip | NOT STARTED |  |
| AC-P8-D03 | §13 P8 | Sync from members | NOT STARTED |  |
| AC-P8-D04 | §13 P8 | Admin commits | NOT STARTED |  |
| AC-P8-D05 | §13 P8 | Member removal + isolation tests | NOT STARTED |  |
| AC-P8-D06 | §13 P8 | Divergence recovery | NOT STARTED |  |

### Phase 9 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P9-D01 | §13 P9 | ADR-010 decided | NOT STARTED |  |
| AC-P9-D02 | §13 P9 | File transfer | NOT STARTED |  |
| AC-P9-D03 | §13 P9 | Voice messages | NOT STARTED |  |
| AC-P9-D04 | §13 P9, §5.4 | Profile avatars | NOT STARTED |  |

### Phase 10 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P10-D01 | §13 P10 | Calls feasibility experiment | NOT STARTED |  |
| AC-P10-D02 | §13 P10 | ADR-011 decided | NOT STARTED |  |
| AC-P10-D03 | §13 P10 | Real-time calls | NOT STARTED |  |

### Phase 11 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P11-D01 | §13 P11 | Threat-model review | NOT STARTED |  |
| AC-P11-D02 | §13 P11 | Fuzzing | NOT STARTED |  |
| AC-P11-D03 | §13 P11 | Crash recovery | NOT STARTED |  |
| AC-P11-D04 | §13 P11 | Backup / restore | NOT STARTED |  |
| AC-P11-D05 | §13 P11 | Revocation audits | NOT STARTED |  |
| AC-P11-D06 | §13 P11 | External review | NOT STARTED |  |

### Phase 12 — deliverables (§13)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-P12-D01 | §13 P12 | E-11 MDK/OpenMLS cost at 100…10 000 members | NOT STARTED |  |
| AC-P12-D02 | §13 P12 | E-12 hub fan-out over I2P | NOT STARTED |  |
| AC-P12-D03 | §13 P12 | ADR-016 decided | NOT STARTED |  |
| AC-P12-D04 | §13 P12 | I2P-hosted relays | NOT STARTED |  |
| AC-P12-D05 | §13 P12 | Group hubs | NOT STARTED |  |
| AC-P12-D06 | §13 P12 | Tier B groups | NOT STARTED |  |
| AC-P12-D07 | §13 P12, §6.6, ADR-020 | I2P routing app component for hubs (id in the app-owned range ≥ `0xF000`) | NOT STARTED |  |

### Product acceptance tests (§15.1)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-T-01 | §15.1 | Valid / tampered / expired ContactCard and Invitation | NOT STARTED |  |
| AC-T-02 | §15.1 | Invitation reuse after consumption | NOT STARTED |  |
| AC-T-03 | §15.1 | Enrollment replay and concurrent claims | NOT STARTED |  |
| AC-T-04 | §15.1 | Interrupted enrollment, restart | NOT STARTED |  |
| AC-T-05 | §15.1 | Bootstrap credential expiry/rotation | NOT STARTED |  |
| AC-T-06 | §15.1 | Authorized / unauthorized / revoked client (product level) | NOT STARTED |  |
| AC-T-07 | §15.1 | Revoke with an established two-way session (product level) | NOT STARTED |  |
| AC-T-08 | §15.1 | Contact LeaseSet key not in ecies_static_pub[] → peer_key_mismatch | NOT STARTED |  |
| AC-T-09 | §15.1 | Other contacts unaffected after revoke | NOT STARTED |  |
| AC-T-10 | §15.1 | Destination allowlist: unknown Destination dropped | NOT STARTED |  |
| AC-T-11 | §15.1 | i2pd restart / core restart recovery | NOT STARTED |  |
| AC-T-12 | §15.1 | Corrupted MLS state detected | NOT STARTED |  |
| AC-T-13 | §15.1 | Duplicate frame / MLS ciphertext | NOT STARTED |  |
| AC-T-14 | §15.1 | Lost ACK | NOT STARTED |  |
| AC-T-15 | §15.1 | Offline recipient, reconnect | NOT STARTED |  |
| AC-T-16 | §15.1 | Concurrent commits in one epoch; publish-before-apply | NOT STARTED |  |
| AC-T-17 | §15.1 | Divergence that cannot converge: `FORKED`, sending halts, recovery works | NOT STARTED |  |
| AC-T-18 | §15.1 | Catch-up from another member | NOT STARTED |  |
| AC-T-19 | §15.1 | Group removal | NOT STARTED |  |
| AC-T-20 | §15.1 | Group removal isolation | NOT STARTED |  |
| AC-T-21 | §15.1 | Transport offer under ask/never | NOT STARTED |  |
| AC-T-22 | §15.1 | Marmot byte vectors (engine conformance vectors: KeyPackages, Welcomes, group messages, account proofs) | NOT STARTED |  |
| AC-T-23 | §15.1 | No relay list leakage: no group, KeyPackage or Welcome carries a relay URL or the Nostr routing component | NOT STARTED | engine level shown by E0-5 (AC-P0-07); the product-level test runs through the core from Phase 3 |
| AC-T-24 | §15.1 | Concurrent clients on one profile | NOT STARTED |  |
| AC-T-25 | §15.1 | Agent permission denial; approval flow; idempotent send | NOT STARTED |  |
| AC-T-26 | §15.1 | Prompt-injection tagging | NOT STARTED |  |
| AC-T-27 | §15.1 | Transit settings | NOT STARTED |  |
| AC-T-28 | §15.1 | Protocol mismatch: explicit error, no downgrade | NOT STARTED |  |
| AC-T-29 | §15.1 | Database restore / rollback detected | NOT STARTED |  |

### MVP acceptance gate (§15.3)

| ID | Spec | Criterion | Status | Evidence / note |
|---|---|---|---|---|
| AC-MVP-01 | §15.3 | Two clients enroll via Invitation (QR or URI) | NOT STARTED |  |
| AC-MVP-02 | §15.3 | Marmot 1:1 established | NOT STARTED |  |
| AC-MVP-03 | §15.3 | Text only through authorized Encrypted LeaseSets, MLS-protected | NOT STARTED |  |
| AC-MVP-04 | §15.3 | Unauthorized clients get no useful access; revocation verified | NOT STARTED |  |
| AC-MVP-05 | §15.3 | Outbox/ACK/retry/dedup survive disconnects and restarts | NOT STARTED |  |
| AC-MVP-06 | §15.3 | Identity, Destination, credentials, MLS state survive restarts | NOT STARTED |  |
| AC-MVP-07 | §15.3 | No clearnet or public-LeaseSet fallback (product traffic audit) | NOT STARTED |  |
| AC-MVP-08 | §15.3 | Security failures fail closed and are visible | NOT STARTED |  |
| AC-MVP-09 | §15.3 | Agent performs steps 1–5 unattended | NOT STARTED |  |
| AC-MVP-10 | §15.3 | Transit option works as specified | NOT STARTED |  |

## Audit log

| Date | Version | Change |
|---|---|---|
| 2026-12-05 | 1 | Register enumerated (149 criteria) and audited against repository evidence: 6 complete (i2pd pin, ADR skeletons, Phase 0 [TV] items, F-1, F-11, E-1). Repository re-created with a single initial commit; E-1 evidence to be re-recorded by its first CI run (see `docs/plans/e1-results.md`). |
| 2026-12-06 | 1 | E-1 evidence of record added from CI run 47624809544 (commit `e8ada067`, 10/10 modes PASS, V1–V8 ok): AC-P1-E01 evidence column updated to the run link and `runs/e8ada067…/e1/47624809544-1/` path; `docs/plans/e1-results.md` Evidence of record tabulated (run ID, commit, path) and observations of cases 6/7 recorded as seen in the CI logs. No criteria text changed. |
| 2026-12-06 | 1 | F-4 implemented: patches 0004 (allowlist) and 0005 (test-only control), unit test `test-allowlist`, stand modes `f4allow`/`f4deny`/`f4revoke`, CI suite 13 modes. AC-P1-F04 IN PROGRESS → IMPLEMENTED — VERIFICATION PENDING (local evidence in `docs/plans/f4-results.md`); COMPLETE only with the CI run of record. Tallies unchanged (6 / 149). |
| 2026-12-06 | 1 | F-4 evidence of record added from CI run 47668564077 (commit `19c2cac725d8b4b62ece67f4f3cd6919e2883c05`, 13/13 modes PASS, V1–V8 ok): AC-P1-F04 IMPLEMENTED — VERIFICATION PENDING → COMPLETE (evidence column now links run 47668564077 and `runs/19c2cac…/e1/47668564077-1/`); tallies 7/149 (4 %), Phase 1 4/32 (~35 %). `docs/plans/f4-results.md` evidence of record and observations of the three F-4 modes recorded as seen in the CI logs. No criteria text changed. |
| 2026-12-07 | 1 | Review of the F-4 evidence commit: README dashboard table repaired (a blank line split it, rows from "Next" on did not render), README Phase 1 share aligned with the register (~35 %), AC-P1-F04 evidence column given the `ci-evidence` path the previous entry refers to, `f4-results.md` evidence path made concrete and the local/CI split of the observations made explicit. No status or criteria change. |
| 2026-12-07 | 1 | ADR-018 proposed (Option A: the core builds the Encrypted LeaseSet over I2CP). Findings recorded in the ADR: stock i2pd cannot ingest a client-built DH-auth LeaseSet (store hash indeterminate, no inner layer); the F-4 options were read only by `ClientDestination`, so I2CP sessions ignored them although AC-P1-F04 was recorded COMPLETE and the fork README said otherwise (the F-4 stand tested only a server tunnel); publish confirmation and upstream type-5 verification do not prove the floodfill holds the new version (moved to F-5). Patches 0006 (F-4 options in `LeaseSetDestination`) and 0007 (F-12). New criterion AC-P1-F12 (denominator 149 → 150). AC-P1-F02 BLOCKED → IN PROGRESS (fork part per ADR-018), AC-P1-F03 BLOCKED → NOT STARTED (core, Phase 4), AC-P1-G02 → IMPLEMENTED — VERIFICATION PENDING, AC-P1-F12 → IMPLEMENTED — VERIFICATION PENDING. Total row corrected (it still said 6 / 149 after the F-4 evidence commit). Tallies: 7 / 150 complete. |
| 2026-12-07 | 1 | ADR-018 evidence of record added from CI run 47778299808 (commit `6789e52891d6cf27757177ec350d907ee7a89cde`, 17/17 modes PASS, V1-V8 ok): AC-P1-F12 and AC-P1-G02 -> COMPLETE (owner confirmed ADR-018 Option A, 2026-12-07; evidence columns link the run and `runs/6789e52…/e1/47778299808-1/`); F02/F04 evidence updated with this run; tallies 9/150 (6 %), Phase 1 6/33 (~40 %), weighted ≈ 6 %. Attempt 47712375941 (invalid, 15/17) left as-is: its evidence dirs are untouched; its failures were test-side and fixed by the stand patch on `bf7a0cb`→`6789e52`. ADR-018 Status: accepted (2026-12-07, owner). No criteria text changed. |
| 2026-12-07 | 1 | CI run 47712375941 on the ADR-018 commit `bf7a0cbd`: invalid, 15/17 modes. Both failures were test-side. `els1` ran at 23:59 UTC: floodfills drop a LeaseSet with less than 51 s left, and the Encrypted LeaseSet expiry is capped at midnight. This daily window is recorded as ADR-018 fact 8, with core requirement C-5 and measurement in E-5. In `elsdeny` the stand-in core answered two LeaseSet requests in one second with the same `published`; F-12 refused the second as specified. Fixes: a UTC-midnight start guard in `e1-run.sh`, and a strictly increasing `published` in the stand-in. Criteria unchanged; statuses unchanged. |
| 2026-12-07 | 1 | F-8 implemented: patch 0008 (I2CP on a Unix socket, TCP only with `i2cp.tcp`, `AdoptSocket`; INIM control channel with the CBOR profile of ADR-003; key-ring and allowlist operations at run time), unit tests `test-cbor`, `test-control`, `test-i2cp-unix`, stand modes `ctl1`, `ctl2`, CI suite 19 modes; all other stand modes now set `i2cp.tcp = true`. AC-P1-F08 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING (local evidence in `docs/plans/f8-results.md`); COMPLETE only with the CI run of record. Total row corrected (it still said 7 / 150 ≈ 5 % after the ADR-018 evidence commit; the tallies above said 9 / 150). Tallies: 9 / 150 complete, 8 in progress or pending, 133 not started. No criteria text changed. |
| 2026-12-07 | 1 | Parallel work map added (owner request): lanes L1 fork (serial), L2 stand experiments, L3 Rust core; items to start now and items that wait, rules for shared files, register rows and evidence. No status or criteria change. |
| 2026-12-07 | 1 | F-8 evidence of record added from CI run 47875968196 (commit `4d4732682fed3596b6f2a10b594064703e708445`, 19/19 modes PASS, V1-V8 ok): AC-P1-F08 -> COMPLETE; tallies 10/150 (6 %), Phase 1 7/33 (~45 %), Total row 10/150. S3a (file layer, `nobody`) checked in CI only: on the proot stand it cannot reproduce (single real uid; micro-test 0600 socket + `nobody` connect -> CONNECT_OK), documented in f8-results.md pre-push check. Criteria text unchanged (owner verdict: Variant A). |
| 2026-12-08 | 1 | L2 branch `l2/e2-keyring`: E-2 stand mode `e2` (criteria [e2-test-matrix.md](plans/e2-test-matrix.md), fixed before the first run), selftest 132, CI suite 20 modes, V7/V8 extended to `e2`. AC-P1-E02 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING (local evidence in `docs/plans/e2-results.md`); COMPLETE only with the CI run of record. Per the parallel-work rule only this branch's rows changed; the tallies are recomputed by whichever commit lands later (from this branch alone: in progress / verification pending 8 → 9, not started 133 → 132; complete unchanged). No criteria text changed. |
| 2026-12-08 | 1 | E-2 evidence of record added from CI run 47915914631 (commit `594bd82602b8f050646cf819ed91956ffc8aeaa1`, post-merge `main`, 20/20 modes PASS, V1-V8 ok): AC-P1-E02 -> COMPLETE (evidence column links the run and `runs/594bd82602b8f050646cf819ed91956ffc8aeaa1/e1/47915914631-1/`); tallies 11/150 (7 %), Phase 1 8/33 (~48 %). No criteria text changed. |
| 2026-12-08 | 1 | L2 branch `l2/e4-reply-path`: E-4 stand mode `e4` (criteria [e4-test-matrix.md](plans/e4-test-matrix.md), fixed before the first run; criterion 6's upper bound revised once, + 60 s → + 75 s, from the cleanup-timer code, before any CI run, recorded in the matrix), selftest 139, CI suite 21 modes, `e1` job timeout 120 → 150 min, V7/V8 extended to `e4`. AC-P1-E04 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING (local evidence in `docs/plans/e4-results.md`); COMPLETE only with the CI run of record. The answer also closes the [TV] note in spec §6.5 step 3 at the next spec revision, and raises one design point for ADR-005 / F-4 (allowlist while an invitation is outstanding). Only this branch's rows changed; tallies recomputed by the later commit (from this branch alone: in progress / verification pending 7 → 8, not started 132 → 131). No criteria text of other items changed. |
| 2026-12-08 | 1 | F-5 implemented: patch 0009 (destination events over the control channel; `subscribe` / `unsubscribe`; upstream's type-5 publish verification now compares the floodfill's copy, ADR-018 fact 6), unit test `test-events`, stand modes `ev1`, `ev2`, CI suite 21 modes. AC-P1-F05 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING; AC-P1-F02 IN PROGRESS → IMPLEMENTED — VERIFICATION PENDING (its confirmation event). Criteria 5 and 8 of `ev1` corrected after the first local run, before delivery, reason in `f5-test-matrix.md`. `ctl*` S4 accepts the F-5 operation list (addendum in `f8-test-matrix.md`). Effort formula corrected to Phase 1 0.45 (6.5 %, still ≈ 6 %). Tallies: 10 / 150 complete, 8 in progress or pending, 132 not started. |
| 2026-12-09 | 1 | CI run 48097667452 on the F-5 commit `636e769` (23 modes): `build` ok; `e1` 22/23 PASS, V8 FAIL on `case5` only, not of record. Cause: E-1 case 5 counted every floodfill lookup of srv's store hash in the cache-hit window, and srv's own publish verification looked up the same hash 2 s after the cache-hit reply. The fault predates F-5; about one run in ten is exposed to it. Fix: test-only patch `0010` (`INIM_TEST_HOOKS`: the reply path of each `DatabaseLookup`, logged on the floodfill and by the requester) and exact attribution in `e1-lib.sh` (`dblookup_requesters`). A lookup is excluded only when srv provably sent it, and resolve1's own lookup must be attributed to cli (positive control, V8 marker). Case 6 counts the client's lookups the same way: its schedule rule gave a client lookup to srv in a local run, a fail-closed error; no CI run was affected. Selftest 139 → 153. Criteria text unchanged; both measurement corrections are dated and explained in `e1-test-matrix.md`. AC-P1-E01 stays COMPLETE: its runs of record passed the stricter old count (no lookup at all in the window). F-9 moves to patch `0011`. No status change: F-05 and F-02 wait for the rerun. |
| 2026-12-09 | 1 | F-5 evidence of record added from CI run 48239812765 (commit a43b8ef, 23/23 modes PASS, V1-V8 ok): AC-P1-F05 and AC-P1-F02 -> COMPLETE (evidence columns link the run and runs/a43b8ef.../e1/48239812765-1/); tallies 13/150 (8 %), Phase 1 10/33 (~50 %), effort formula Phase 1 0.50 (7.1 %). Attempt 48161408114: 23/23 modes but V8=FAIL from the coders merge of the E-2 branch (run_e2 outcome lines lost), fixed in a43b8ef as a coder-side defect; the case5/case6 lookup-attribution patch passed in both. Criteria text unchanged. |
| 2026-12-09 | 1 | E-4 closed out (L2): stand mode `e4` PASSED in CI run 48239812765 (commit a43b8ef, 23/23 modes PASS, V1-V8 ok, evidence runs/a43b8ef.../e1/48239812765-1/e4-*/); AC-P1-E04 -> COMPLETE with the run in its evidence column; e4-results.md Verdict PASSED with the run of record. Branch l2/e4-reply-path merged into main (same tree as the delivery commit 95c69c0, tree 70da295), deleted as merged; pre-delivery branch f5 deleted as merged. Tallies 14/150 (9 %), Phase 1 11/33 (~53 %), effort formula Phase 1 0.53 (7.5 %). Criteria text unchanged. |
| 2026-12-09 | 1 | L2 branch `l2/e6-capacity`: E-6 stand mode `e6` (criteria [e6-test-matrix.md](plans/e6-test-matrix.md), fixed before the first run, not revised), selftest 156 (T154–T156), CI suite 24 modes (with F-5's `ev1`/`ev2`), V7/V8 extended to `e6`. AC-P1-E06 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING (local evidence in `docs/plans/e6-results.md`); COMPLETE only with the CI run of record. Capacity published for spec §7.5: T ≤ 82 client entries + leases per Encrypted LeaseSet (bounds contacts, outstanding invitations and group-mesh peers per Destination); bucket proposal for F-3 (AC-P1-F03 unchanged). Router findings (DatabaseStore sizing = upstream `117364a0`; `LeaseSet2::VerifySignature` writes before the buffer on the I2CP path, also in upstream master; F-12 size cap 4040 bytes) go to the L1 queue as a proposal patch with unit test `test-leaseset-limits` (branch `l1/e6-limits-proposal`), not numbered by this branch. Only this branch's rows changed; tallies recomputed by the later commit (from this branch alone, on top of `main` 308c6f8: in progress / verification pending 5 → 6, not started 132 → 131; complete stays 14). No criteria text of other items changed. |
| 2026-12-09 | 1 | E-6 closed out (L2): stand mode `e6` PASSED in CI run 48338477670 (commit 28e0354, 24/24 modes PASS, V1-V8 ok, evidence runs/28e0354.../e1/48338477670-1/e6-20261209T173008Z/, e6_largest_verified_T=82 ls_len=3991); AC-P1-E06 -> COMPLETE; e6-results.md Verdict PASSED with run of record. L1 proposal 0011 (found in branch l1/e6-limits-proposal, tree 58ccc949) awaits the main reviewer decision. Tallies 15/150 (10 %), in progress 6 (5 IN PROGRESS + B-06), not started/verified 129 (125 NOT STARTED + 4 NOT VERIFIED), Phase 1 12/33 (~58 %), effort formula Phase 1 0.58 (8.0 %). Criteria text unchanged. |
| 2026-12-09 | 1 | L1 proposal from E-6 (branch `l1/e6-limits-proposal`, on top of `l2/e6-capacity`): patch `0011` — DatabaseStore messages sized to the LeaseSet (backport of upstream `117364a0`, in no release up to 3.0.0.1), `LeaseSet2::VerifySignature` without `buf[-1]` (before the heap allocation on the I2CP path; still in upstream master), F-12 refuses an Encrypted LeaseSet2 over 4040 bytes; unit test `test-leaseset-limits` (workflow, V2). F-9 moves to `0012` (as `0010` moved it before). Evidence in [e6-results.md](plans/e6-results.md) (AddressSanitizer runs, unit tests). No register status moves: AC-P1-F12 stays COMPLETE (the cap is a stricter refusal, covered by the new unit test and by `e6`). The main reviewer may keep `0011` for F-9 instead; then this patch lands after it as `0012` unchanged unless F-9 touches `tests/Makefile`. |
| 2026-12-09 | 1 | L1 proposal patch 0011 (LeaseSet size limits from E-6) landed in main (branch l1/e6-limits-proposal, commit e26f605): CI run 48384100104 on the branch (build 6 min / e1 111 min), 11 patches (V1/V4), test-leaseset-limits: all checks passed in both builds, 24/24 modes PASS, e6_largest_verified_T=82 ls_len=3991. F-9 moves to 0012. No register status moves (AC-P1-F12 stays COMPLETE). Criteria text unchanged. |
| 2026-12-10 | 1 | F-9 implemented (L1, main reviewer): fork patch `0012` — I2CP passes protocols 19/20 through, so the [TV] closes as present; session option `inim.requireDatagramSender` binds a Datagram2/3 sender to the delivering ratchet session's static key through its cached LeaseSet (or verifies a Datagram2 signature over the target's hash) and drops the rest, counted; `FindCachedLeaseSet` (no lookup on inbound traffic); backport of upstream `de22c170` (I2CP payload over 62 686 bytes refused; before, a heap overflow). Unit test `test-datagram-sender`, mutations M1–M11 killed, ASan before/after for the payload limit; stand mode `dg1` (criteria [f9-test-matrix.md](plans/f9-test-matrix.md), fixed before the first run), CI suite 25 modes, V2/V5/V7/V8 extended. AC-P1-F09 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING (local evidence in [f9-results.md](plans/f9-results.md)); COMPLETE only with the CI run of record. Tallies: complete 15 / 150 unchanged; in progress / pending 6 → 7; not started 125 → 124. ADR-002 gets the F-9 facts (no decision). No criteria text changed. |
| 2026-12-10 | 1 | F-9 decision of record (run 48447136011, build 6 min / e1 116 min): CI on branch l1/f9-datagrams (commit ce31d2e) passed 25/25 modes, V1–V8 ok, 12 patches, 10 unit tests incl. test-datagram-sender all checks passed in both builds; dg1 PASS with all criteria (4 bound, 2 key_mismatch claiming T, drop report key_mismatch=1, on(S)=1 on(S2)=0, control 9 delivered with no F-9 line). Merged to main (ff), AC-P1-F09 → COMPLETE; tallies 16 of 150 (10 %), effort ≈ 8 % (8.4), Phase 1 13/33. Local dg1 attempts 1–2 had setup failures during a proot fork outage (environment, not criteria) |
| 2026-12-10 | 1 | Hardening patch `0013` (L1, on top of `0012`): a remote LeaseSet’s static key is read only for X25519-based key types at six call sites (`Datagram.cpp` ×3, `Streaming.cpp` ×2, `Destination.cpp` ×1) through one helper `GetRatchetStaticKey`; any other key type is a mismatch, never a raw read. Unit test `test-ratchet-static-key` (11th fork test: workflow V2, V5). INIM’s I2CP path was not exposed (F-9 binds the sender), but the stock surfaces still in the fork were. Delivered for the owner’s decision before any public push: the same flaw is in upstream i2pd and disclosure is the owner’s call. Local commit/branch only until the owner commands a push. CI suite unchanged (25 modes); one later F-9 CI run of record may cover `0013` too. AC-P1-F09 stays COMPLETE, no register status moves, no criteria text changed. |
| 2026-12-10 | 1 | CI run 48497115929 on branch l1/f9-datagrams (commit 10858de, patch `0013`): `build` ok (13 patches, 11 unit tests, all checks passed in both builds; V1–V6 ok); `e1` not of record (V7, V8 FAIL). Only `case1` reached its stand: READY (4/4 nodes, type-5 2/2), then srv's log had a "Can't publish LeaseSet" line and the round 9 item 4.6 fail-hard ended the case. That exit stopped no routers and kept no logs: the four routers held ports 20111–20114, and the 24 later modes failed at stand start ("NTCP2: Failed to bind … Address already in use", ff pair gate). Reproduced locally with a forced fail-hard. Not a finding on `0013`: 24 modes never ran, and `0013` does not touch the publish code. Harness fix, no criteria changed: `abort_case` on the fail-hard exit (stops the stand, keeps `<router>-pubfail.log` and `pubfail.txt`), a busy-port guard before the stand start (`E1_STAND_PORTS_BUSY`), and a per-mode leak check in `ci-e1-cases.sh` (`HARNESS LEAK` fails the job). The next CI run on the fix commit is the run of record for `0013`. No register status moves. |
| 2026-12-10 | 1 | CI run 48535897678 on branch l1/f9-datagrams (commit 5061935: `0013` plus the e1 harness fix): `build` ok; `e1` 24/25 PASS, not of record (V8 FAIL on `elsrevoke` only). The harness fix held: all 25 stands READY on the first start, no `HARNESS LEAK`, no `E1_STAND_PORTS_BUSY`. `elsrevoke` criterion 1 failed (positive control: client A's single ping reaches the owner before the republish). A resolved the owner (result=0) and sent the ping at 12:51:33; srv's inbound endpoint never received it. At the send time an 808-byte garlic message (the ping's size) reached a transit outbound-tunnel endpoint on cli, and no inbound gateway on any router logged it. In the green run 48447136011 the same ping went OBEP ff1 → IBGW ff2 → srv within one second. No error, F-4 allowlist, session-limit or static-key-mismatch line on any router. Cause: upstream tunnel routing on the 4-router stand. Not a finding on `0013` (it touches no tunnel code). First failure of this criterion in 12 recorded runs; `elsrevoke` passed 2/2 locally on the same tree and binary. Criteria unchanged; the next CI run on the branch head is the run of record for `0013`. No register status moves. |
| 2026-12-10 | 1 | CI run 48592462372 on branch `l1/f9-datagrams` (commit `e234e74`): `build` 6 min / `e1` 116 min; **25/25 modes PASS, V1–V8 ok, 13 patches, 11 unit tests (incl. `test-datagram-sender`, `test-ratchet-static-key`) all checks passed in both builds**. This is the run of record for fork patches `0012` (F-9) + `0013` (hardening, static key only for X25519) + the e1 harness fix (stand stopped on any exit, port and leak guards). The harness fix held: all 25 stands READY on the first start, no `HARNESS LEAK`, no `E1_STAND_PORTS_BUSY`; `elsrevoke` criterion 1 PASSED (the single ping reached srv). Raw logs `evidence` branch, `runs/e234e74062973673c4d0e23a57a88cf2547f5d0c/e1/48592462372-1/`. Merged to `main` (ff). No register status moves (AC-P1-F09 stays COMPLETE); no criteria text changed. |
| 2026-12-11 | 1 | F-7 implemented (L1, fork patch `0014`): HTTP/SOCKS proxies, SAM, BOB, web console, I2PControl, UPnP not built; no shared local destination; address book off (b32/b33 parsing only); tunnels.conf server tunnels only in `-DINIM_TEST_HOOKS` images (the e1 stand's srv); an option that asks for a stripped surface stops the router before NetDB with exit 1. Also: link order (client library first), `Log::Run` drains its queue at stop (lines were lost), `test-control` C7 race (coders-notes) fixed. Local: both images clean, 12/12 unit tests, `f7-build-check.sh` and `f7-surface-check.py` PASS in both images, mutations M1–M7 killed, the surface check fails on the `0013` image as it should. AC-P1-F07 → IMPLEMENTED — VERIFICATION PENDING; COMPLETE needs the CI run of record ([criteria](plans/f7-test-matrix.md)). Tally fix: the register had 124 NOT STARTED rows against a tally of 123; with F-07 moved the tally (16 + 7 + 127 = 150) matches the rows again. Finding (outside F-7): F-8's I2CP and control-channel refusals used only `ThrowFatal`, a no-op on Linux — the router kept running without that server ([f7-surfaces.md §4](plans/f7-surfaces.md)); owner decision the same day: they stop the router (patch `0015`, next line). |
| 2026-12-11 | 1 | Owner decision (ADR-008 amended): an I2CP or control-channel start error stops the router. Fork patch `0015`: the listen policy and both socket paths are checked before NetDB, other start errors stop the router right after the client context (exit 1, `INIM fork F-8: …`); nothing at an occupied path is touched; stale sockets still replaced. Unit U7, U8 in `test-i2cp-unix`; rows D1–D8 in `f7-surface-check.py`; mutations M8–M11 killed; local: both images 12/12 unit tests, surface check 99 (regular) / 96 (test-hook) checks. AC-P1-F08 stays COMPLETE; the amendment is verified by the F-7 run of record (one CI run for `0014` + `0015`). |
| 2026-12-11 | 1 | F-7 + F-8 amendment evidence of record (run 48783172815 on `l1/f7-surfaces`, commit `6a41ab3`): `build` 7 min / `e1` 116 min; 25/25 modes PASS, V1–V8 ok, 15 patches; 12 unit tests both images (`test-stripped-surfaces` 115 checks ×2, `test-i2cp-unix` U1–U8 ×2), `OK: F-7 surfaces absent in regular build` / `in INIM_TEST_HOOKS build (server tunnels present)`, `f7-surface-check` 99/96 checks (D1–D8). Merged to `main` (ff), branch deleted. AC-P1-F07 → COMPLETE; AC-P1-F08 amendment verified by the same run (status stays COMPLETE). Tallies: complete 17 of 150 (11 %), effort ≈ 9 % (8.9), in progress 6, Phase 1 14/33 (~63 %). |
| 2026-12-12 | 1 | F-6 implemented (L1, fork patch `0016`): router-level control operations `transit.get`, `transit.set` (the answer is the state read back in the router thread: the router-confirmed result of spec §7.7), `router.subscribe` / `router.unsubscribe`, event `transit` (reason `control`, or `router` for the router's own change, found by a 1 s watcher: the graceful shutdown on SIGINT); congestion cap recomputed at once (`G` while transit is off); `m_AcceptsTunnels`, share and transit limit atomic; accepted/declined counters for transit build request records. Unit test `test-transit` T1–T9 (13th fork test; V2 needs its marker from both images), `test-control` C1 now twelve operations; stand mode `tr1` (I2CP sessions on cli with `explicitPeers` = srv, so every build request goes to srv; CI suite 26 modes, V7/V8 extended). Local: both images 13/13 unit tests, mutations M1–M8 killed (M7, M8 on the stand), `tr1` PASS on the first stand start, regression `ctl1`, `ev1`, `case1` PASS; the 16 patches applied fresh give the working tree. Criteria fixed before the first run; the stand rows were revised once before any run (explicit peers instead of ordinary peer selection, reason in the matrix). AC-P1-F06 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING; COMPLETE with the CI run of record. Effort line corrected: the formula used Phase 1 weight 14 and done 0.58; the phase table has weight 12 and done ~63 %: (2×0.7 + 12×0.63) / 104 = 8.6 %, still ≈ 9 %. Tallies: 17 / 150 complete, 7 in progress or pending (5 IN PROGRESS + B-06 + F-06), 126 not started or not verified. |
| 2026-12-12 | 1 | F-6 first CI run 48940194123 (commit 3149158) red: build job and V1–V6 ok, 25 of 26 stand modes passed (`tr1` among them), V8 FAIL on `e6` (criteria 1 and 5: `leases=1` at every point). Cause: an upstream I2CP race, not F-6 — `I2CPDestination::PostCreateNewLeaseSet` drops every LeaseSet update that arrives while the client creates one and never asks again; srv's second inbound tunnel came milliseconds after the request. Not rerun as is. Fork patch `0017` queues the update and requests a new LeaseSet after the client's answer ([i2cp-ls-update.md](plans/i2cp-ls-update.md), criteria fixed before its first run); stand mode `lsq1` holds the client's answer (27 modes). Local: `lsq1` PASS, MQ1/MQ2 killed, regression `e6` (the race occurred and was repaired), `els1`, `elsrevoke`, `e2`, `dg1` PASS, unit tests in both images, 17 patches applied fresh give the working tree. F-6's criteria unchanged; AC-P1-F06 stays IMPLEMENTED — VERIFICATION PENDING until the run of record carrying `0016` + `0017`. Upstream candidate noted in `i2pd-fork/UPSTREAM.md`. |
| 2026-12-12 | 1 | F-6 second CI run 48956980581 (commit acc331e) red on `lsq1` row 3 only: 26 of 27 modes passed, `tr1` among them, and `e6` hit the upstream race again and passed through `0017` (first request 1 lease, then 3). Row 3 ("at most one further request in 20 s") was a wrong criterion: cli built two inbound tunnels in that window, one request each. A local rerun showed a second flaw of `lsq1`'s setup (with no outbound tunnel yet, the readiness timer folds all updates into one request, nothing is queued). `lsq1` amended after its first run — owner decision required: row 3 = further requests no more than the inbound tunnels created since the first answer; session with a zero-hop outbound tunnel; rows 0–2 unchanged ([i2cp-ls-update.md](plans/i2cp-ls-update.md)). Local: PASS ×3 with the same picture, MQ1/MQ2/MQ3 (loop) killed. `0017` and F-6's criteria unchanged; AC-P1-F06 stays IMPLEMENTED — VERIFICATION PENDING. |
| 2026-12-12 | 1 | F-6 third CI run 48976767152 (commit 8a5b622) red in the build job: `f7-surface-check` D3 (regular) — the router refused to start correctly (F-8 line, before NetDB) but never exited. Fork patches unchanged since the green build of run 48956980581. Cause: two upstream races in `Log::Stop ()` — a lost wakeup (check of `m_IsRunning`, then a wait without condition; `WakeUp ()` without the mutex) and a flush racing the logging thread — hit when the logger stops right after starting, as on an F-8 refusal; locally 2 hangs in 40 runs of D3. Fork patch `0018`: `Queue::WaitUntil` under the queue mutex, `WakeUp ()` under it, `m_IsRunning` atomic, `Stop ()` joins before flushing ([log-stop.md](plans/log-stop.md), criteria fixed before its first run); unit test `test-log-stop` (150 000 Start/Stop cycles with a watchdog; 14th fork test, V2 needs it in both images). Local: D3 100 runs 0 hangs, ML1/ML3 killed, all unit tests and F-7 checks in both images, 18 patches applied fresh give the working tree. F-6's criteria unchanged; AC-P1-F06 stays IMPLEMENTED — VERIFICATION PENDING until the run of record carrying `0016`–`0018`. |
| 2026-12-12 | 1 | F-6 evidence of record: CI run [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875) (commit `9cc50cf`, branch `l1/f6-transit`): `build` 7 min / `e1` 123 min; 27/27 modes PASS, V1-V8 ok, 18 patches (`0016`-`0018`); `tr1` 0-10 OK (3 policy changes applied, cap G at transit off), `lsq1` 0-3 OK (row 3 N=2 <= M=2, zero-length outbound setup), `e6` 2 leases at every point T=82 (`0017` caught the race in CI); `test-transit` x2 `test-log-stop` x2 `f7-surface-check` 99/96; AC-P1-F06 -> COMPLETE; totals 18/150 (12 %), Phase 1 15/33 |
| 2026-12-13 | 1 | F-6 close-out completed: the README dashboard still showed 16 of 150 (10 %, ≈ 8 %) — not updated since F-9, also missed by the F-7 close-out — now 18 of 150 (12 %, ≈ 9 %) as this register; audit date 2026-12-12 in both. Local `e1` run outputs of 2026-12-08 (`i2pd-fork/scripts/e1/`, `e1-summary.txt`; about 9.8 MB, 10-patch tree, no F-6 evidence) had been committed with `9963849`; removed, and local run outputs are ignored (`.gitignore`). ADR-009 records the F-6 verification. No criterion or status changed. |
| 2026-12-13 | 1 | F-10 implemented (L1, fork patch `0019`; the pinned base and the series were done earlier): the router as a library inside the app's process. C API `daemon/InimEmbed.h` (`libi2pdembed.a`): `inim_router_start` runs `Daemon_Singleton::init`/`start` with `i2cp.embedded` and `inim.control.embedded`, connections are socketpair ends the router adopts, one start per process. Found on the way: an adopt-only `I2CPServer` never served (no work guard: the idle `io_context` left `run ()`), and option or config errors ended the process (`exit ()` in `Config.cpp`; `ThrowFatal` is `noexcept`) — both fixed in `0019`. "Android JNI library target" read as a native library with a C API: the caller is the core over FFI, frontends never call the router (spec 3), so no JNI bindings (ADR-008). `build-android.sh`: `libinim_i2pd.so` arm64-v8a, API 26, NDK 29.0.14206865, OpenSSL 3.5.10 and Boost 1.89.0 by SHA-256, only the eight API functions exported, 16 KB pages. Reproducible builds: `-ffile-prefix-map` for every object, OpenSSL prefix `/` and its release date; `f10-repro-check.sh` builds the Linux `i2pd` and the Android library twice under different paths, times, locales, umasks, job counts and NDK paths and compares them. Criteria fixed before the first CI run ([f10-test-matrix.md](plans/f10-test-matrix.md)). Local: `test-embed` 73 checks in both images, mutations M1–M8 killed, A1–A8 OK, R1–R3 identical, the `build` and `f10` job steps green with V1–V6, V9, V10 ok, regression stand modes `case1`, `ctl1`, `els1`, `dg1`, `lsq1`, `tr1` PASS; the 19 patches applied fresh give the working tree ([f10-results.md](plans/f10-results.md)). Side fix in the workflow: the version lines no longer pipe into `head` (under `pipefail` a SIGPIPE can fail the step; seen once locally). The phase table's total said 17 / 150 since F-6; now 18 / 150 like the summary. AC-P1-F10 IN PROGRESS → IMPLEMENTED — VERIFICATION PENDING; tallies 18/150 unchanged, in progress 6 (4 + B-06 + F-10). |
| 2026-12-13 | 1 | Parallel-work tables brought up to date: E-3 and E-9 move to Start now — they waited for F-9's and F-7's runs of record, which passed on 2026-12-10 ([48447136011](https://github.com/kidulinim/inim/actions/runs/48447136011)) and 2026-12-11 ([48783172815](https://github.com/kidulinim/inim/actions/runs/48783172815)); E-10 now waits only for the owner's scope decision (AC-P1-G03). E-3 planned for the main reviewer while F-10's CI run is going. No status or criterion changed. |
| 2026-12-14 | 1 | E-3 implemented (L2, stand mode `e3`, the 28th mode; no router change): datagrams against streaming on the same stand — S (I2CP owner on srv, F-9 check on) answers every datagram, E (srv's server tunnel, i2pd's streaming) in front of the probe's TCP application, C and 12 fresh senders on cli; warm, cold, burst, 1 MiB throughput, revocation, overhead ([design](plans/e3-data-plane.md), [criteria](plans/e3-test-matrix.md), fixed before the first CI run). Local: three runs, rows 0–7 OK; decision rule D1–D3 met → [ADR-002](adr/ADR-002-data-plane.md) A (datagram-first; Datagram3 with the sender check, Datagram2 for the retry) proposed ([results](plans/e3-results.md)); regression `case1`, `dg1` PASS, selftest 156. AC-P1-E03 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING, AC-P1-G01 NOT STARTED → IN PROGRESS; in progress 8, not started 124. |
| 2026-12-14 | 1 | F-10 closed out: AC-P1-F10 COMPLETE, verified by CI run of record 49121345409 (jobs `build`, `e1` 27/27 PASS, `f10`; V1–V10 ok; `test-embed` 73 checks in both images). e1 attempt 1: e2 22/24 — the runner paused (all four stand routers silent at 16:07:07–08 and 16:07:12 UTC); two LeaseSet lookups in flight timed out (1.6 s) and their replies arrived 2–5 s later; not related to 0019; e1 attempt 2 is of record. libinim_i2pd.so on CI = local cf3c1b40ef3144d08d9b7f69e2eddacebe260026a4ce05c009140b3d471977c5 (reproducible on another machine); Linux i2pd also equal (91bd221a…). Tallies 21 of 150 (14 %), in progress 5, not started 124; Phase 1 18/33 (~78 %), effort ≈ 10 %. Branch l1/f10-embedded merged to main by fast-forward together with E-3 and deleted. |
| 2026-12-14 | 1 | E-3 closed out: AC-P1-E03 and AC-P1-G01 COMPLETE; ADR-002 decided — A (datagram-first) — by CI run of record 49144302859 (commit 6d83286, 28/28 modes PASS [e1 2 h 11 min], V7/V8 ok), mode e3 in runs/6d83286b71503e1b4796d41b10e462f359702341/e1/49144302859-1/e3-20261213T200730Z/e3.txt; decisions D1–D3 all True (D2 warm p95 d2=3 d3=2 ms <= 1010+50 ms; D3 Datagram3 3768 KiB/s = 136 % of stream 2766 KiB/s). Same run also carried F-10’s code and re-verifies it. Tallies 21 of 150 (14 %), Phase 1 18/33 (~78 %), effort ≈ 10 %. Branch l2/e3-data-plane merged to main by fast-forward and deleted. |
| 2026-12-13 | 1 | L3 branch `l3/phase2-core-skeleton` (lane L3, `crates/` only, nothing under `i2pd-fork/`): Phase 2 core skeleton — workspace `crates/` (inim-cbor, inim-core, inim-ipc, inimd, inim-cli, inim-mdk-pin), own workflow `build-core` (MSRV 1.90 build, fmt, clippy, tests, release check, evidence to `ci-evidence` `runs/<sha>/core/`, validator C1–C6). AC-P2-D01…D07 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING (criteria [p2-test-matrix.md](plans/p2-test-matrix.md), fixed before the first CI run; 69 tests local PASS; mutations M1–M9 and M11 killed, M10 survives with reason). AC-P0-01/02 stay IN PROGRESS with evidence: pin test P1–P5 local PASS; root finding: `mdk-core` 0.8 and the MIP files were replaced upstream on 2026-07-02 (new MDK engine, current tag `v0.23.0`; Marmot v2 spec), so ADR-001 needs a path decision — Path 1 stay (OpenMLS 0.8.3, MIP `0a827b7`, ADR-020 placeholder, ADR-007 option A) or Path 2 evaluate the current engine before Phase 3 (ADR-007 option D) ([p0-pins.md](plans/p0-pins.md)). New ADR-020 proposed. Owner decisions: ADR-001 path, ADR-007, ADR-020, ADR-003 profile confirmation. Only this branch's rows changed; tallies and README dashboard recomputed by the later commit (from this branch alone: in progress / verification pending +7, not started −7; complete unchanged). No criteria text changed. |
| 2026-12-14 | 1 | L3 branch `l3/phase2-core-skeleton`: E-0 (spec v0.12 Phase 0; criteria [e0-test-matrix.md](plans/e0-test-matrix.md) committed before the first run, `5022b3a`). The Path 1 pin crate `inim-mdk-pin` is removed; new crate `inim-mls` runs MDK `v0.23.0` (`cgka-engine`, `storage-sqlite`) over an INIM transport stand-in: E0-1 pins and no transport/relay crate, E0-2 1:1 + invite/remove + identity binding, E0-3 concurrent commits converge, E0-4 crash at each host-contract boundary + SIGKILL stress (15 kills in the row; 150 exploratory), E0-5 no Nostr routing or URLs, E0-6 Welcome sizes (34.5 KB at 100 members; one I2CP payload up to ≈ 180). 13/13 local PASS ([results](plans/e0-results.md)). Two INIM host defects found and fixed (commit recipients = committed roster; scheduler duties H5 for queued sends), none in the engine. Core: two SQLCipher databases with HKDF keys, rusqlite 0.41, one `nostr` (MDK's revision), toolchain 1.97.1 (`crates/rust-toolchain.toml`), dependencies optimized in dev builds; `build-core`: MSRV job builds the engine-free crates on 1.90, validator C1–C7 (`e0-report.txt`), `MIN_TESTS` 78. ADR-001 (Path 2), ADR-004 (engine convergence), ADR-007 (option D + host contract) accepted; ADR-020 corrected (I2P routing component id ≥ `0xF000`, app-owned); ADR-021 drafted. Spec v0.12 updated with E-0 results. AC-P0-01/02 → IMPLEMENTED — VERIFICATION PENDING. |
| 2026-12-14 | 1 | **Spec baseline v0.11 → v0.12** (owner-approved v0.12: MDK engine Path 2, Marmot v2, I2P binding, profiles; E-0, E-3 and F-10 results written in). Register re-based on v0.12 §13/§15.1: new criteria AC-P0-07 (E-0), AC-P3-D09 (profiles = §15.1 "Profiles"), AC-P9-D04 (profile avatars), AC-P12-D07 (I2P routing component for hubs); "Engine crash safety" (§15.1) is AC-P3-D06, reworded; texts updated for AC-P0-02, AC-P3-D01/D02/D05–D08, AC-P7-D03, AC-P8-D04/D06, AC-T-16/17/22/23 (CR-1…CR-4 replaced by the engine's convergence, ADR-004). The new App. B rows (`inim.requireClientAuthLeaseSet`, `inim.allowlist`, `inim.requireDatagramSender`) are the existing F-12, F-4 and F-9 criteria (one criterion in two places). Denominator 150 → 154 (spec growth, no N/A). Tallies recomputed from the rows: 21 complete (13 %), 2 in progress, 11 verification pending, 116 not started, 4 not verified. Effort estimate: Phase 0 done 0.7 → 0.8 (pins decided, E-0 local), Phase 2 0 → 0.6 (implemented, run of record pending) → ≈ 14 %. README dashboard in step. |
| 2026-12-14 | 1 | L3 close-out: the build-core run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) on commit c03f2f8 (jobs msrv + core, 20 min; 79 tests, validation C1-C7 ok) verifies the L3 series (10 patches on b4441bc): AC-P0-01, AC-P0-02, AC-P0-07 and AC-P2-D01-D07 -> COMPLETE (11 criteria). E-0 all 13 rows PASS locally and on CI (E0-1a pins, E0-1b closure 200 crates, E0-2a-c, E0-3, E0-4a-e, E0-5, E0-6 n=2/32/100); the host contract H1-H5 normative (ADR-007 D, ADR-021). Tallies 31 of 154 (20 %), in progress 3, not started 120; Phase 2 7/7 (100 %), effort about 16 %. Local cargo test could not fetch hax-lib-macros (libgit2 ref error, environment, not code); CI is the run of record. |
| 2026-12-14 | 1 | Owner decision: E-10 belongs to the Phase 1 exit gate; Phase 3 (L3) starts with E-10's frame size. AC-P1-G03 → COMPLETE (spec v0.12 §13 and Appendix E updated: question 5 removed, recorded under "Also decided"). E-10 implemented on branch `l2/e10-datagram-size` (lane L2, no router change): stand mode `e10` (29 stand modes), criteria [e10-test-matrix.md](plans/e10-test-matrix.md) fixed before the first CI run, decision rule `i2pd-fork/scripts/e10-decision.py` (n* = the largest n of 1…10 tunnel messages within 5 % of the best payload efficiency at p = 0.002 and p = 0.01; frame size = the Datagram2 payload of n*). Local runs ([results](plans/e10-results.md)): all rows OK; n* = 7, frame size 6568 B (Datagram2), 6753 B as Datagram3; findings: an oversize datagram that fits I2CP is dropped silently by the sender's router (`MessageStatus` 4), a bundled LeaseSet adds about 760 B. AC-P1-E10 NOT STARTED → IMPLEMENTED — VERIFICATION PENDING; COMPLETE with the CI run of record, which also fixes the frame size for ADR-021 item 2. Tallies 32 of 154 (20 %), in progress 4, not started 118; Phase 1 19/33. |
| 2026-12-14 | 1 | E-10 closed out: AC-P1-E10 COMPLETE, verified by CI run of record [49229625256](https://github.com/kidulinim/inim/actions/runs/49229625256) (commit 9d50245, 29/29 modes, V7/V8 ok). Frame size of record: 6571 bytes of datagram payload (n* = 7 tunnel messages; 6751 B as Datagram3), from e10-decision.py on the CI e10.txt. ADR-021 item 2 and spec v0.12 §6.3 and the risk table are updated. Phase 3 moved to Start now. Tallies 33 of 154 (21 %), in progress 3, not started 118; Phase 1 20/33 (~80 %), effort about 17 %. |
| 2026-12-14 | 1 | Owner decisions: the CI job `e1` runs in three parallel parts ([ci-e1-parts.md](plans/ci-e1-parts.md); modes in `i2pd-fork/scripts/e1-parts.txt`); Appendix B rows B-04, B-05, B-07 are verified by test, not marked N/A; B-01/B-03 are enforced in the fork, not by changing the spec text. Implemented on branch `l2/ci-split-appendix-b` (lanes L1 + L2): fork patch `0020` (a session that can publish its LeaseSet must set `inim.requireClientAuthLeaseSet=true` and may not ask for another type or auth type; a reconfigure cannot make such a session public; F-12 refuses PSK client auth), unit test `test-i2cp-session-options` (V2), stand mode `apb` (30th mode, part 3; rows 0–12, [criteria](plans/appendix-b-test-matrix.md) fixed before the first CI run). Local runs ([results](plans/appendix-b-results.md)): on `0001–0020` all rows OK; on `0001–0019` the rows of the gaps fail (a session without the option created, a reconfigure published a plain LeaseSet, a PSK LeaseSet with the session's key accepted and published). AC-P1-B01 … B07 → IMPLEMENTED — VERIFICATION PENDING (B-01, B-03 from IN PROGRESS, B-06 unchanged, B-02, B-04, B-05, B-07 from NOT VERIFIED). Tallies 33 of 154 (21 %), in progress / verification pending 7, not started 114. |
| 2026-12-14 | 1 | First CI run on `7bc4158` ([49365548188](https://github.com/kidulinim/inim/actions/runs/49365548188)), not of record: three attempts, each red in other modes (ev1 criterion 4 twice, e3 twice, f4deny once); `apb` passed all rows in every attempt, `test-i2cp-session-options` green in both images, no `0020` line in any failed mode. Owner decision: stop re-running whole parts. (1) ev1: the probe waits 120 s instead of 60 s for criterion 4 (criterion text unchanged; the first check came 89 s and 67 s after the first publication — [f5-test-matrix.md](plans/f5-test-matrix.md)). (2) One retry of a failed mode inside its part, at most two per part; the failed attempt kept as `failed-<mode>-<UTC>/`, V8 allows one per mode, the result names `e1_passed_on_retry` ([ci-e1-parts.md](plans/ci-e1-parts.md)); selftest T163–T167. The run of record is a fresh run on the next commit of the branch. Tallies unchanged. |
| 2026-12-15 | 1 | Appendix B closed out: AC-P1-B01 … B07 COMPLETE, verified by CI run of record [49414963486](https://github.com/kidulinim/inim/actions/runs/49414963486) (commit 9860baa, the CI split-and-retry commit: run of record clean — 30 modes green in three parts, `apb` rows 0–12 OK, `test-i2cp-session-options` in both images). The first run on `7bc4158` ([49365548188](https://github.com/kidulinim/inim/actions/runs/49365548188), three attempts red in stand modes ev1/e3/f4deny, `apb` green in each) is kept under “First CI run” as a not-run-of-record. Tallies 40 of 154 (25 %), in progress 0, not started 114; Phase 1 27/33 (~85 %), effort about 17 %. |

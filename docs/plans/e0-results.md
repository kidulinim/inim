# E-0 results — MDK engine over an INIM transport stand-in

**Verdict: PASSED.** All 13 rows pass locally and in the CI run of record
[49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) (workflow `build-core`, jobs `msrv` + `core` on 2026-12-14,
79 tests, validator C1–C7 ok, measurements in `e0-report.txt`). Decision rule met → ADR-001 accepted on MDK
`v0.23.0` (`64d29df9`); the host contract H1–H5 goes into ADR-007 (option D)
and ADR-021.

- **Criteria:** [e0-test-matrix.md](e0-test-matrix.md), committed before the
  first run (`5022b3a`, before the code commit).
- **Code:** `crates/inim-mls` — `src/lib.rs` (stand-in binding: peeler, raw
  Welcome seal, Nostr proof signer, engine storage with the HKDF key),
  `src/host.rs` (H1–H5), `tests/e0_*.rs`, `tests/support/` (test network).
- **Machine:** Ubuntu 24.04, 2 cores, Rust 1.97.1, dependencies optimized in
  the dev profile (`crates/Cargo.toml`), workspace crates unoptimized.

## Evidence of record
CI run of record: [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) on commit `c03f2f87c7e3183b71e6f7c750973602f57e50a9` (workflow `build-core`,
jobs `msrv` (4 min) and `core` (15 min), total 20 min). `result.txt`: overall
success; steps msrv=success fmt=success clippy=success tests=success
release=success; **tests_passed: 79**; validation C1–C7 ok. Evidence:
`runs/c03f2f87c7e3183b71e6f7c750973602f57e50a9/core/49204527254-1/` (`result.txt`, `test.log`, `e0-report.txt`,
`clippy.log`, `fmt.log`, `release.log`, `toolchain.txt`). Toolchain rustc
1.97.1 (8bab26f4f), cargo 1.97.1, clippy 0.1.97, cc 13.3.0 — the pinned MDK
toolchain. `e0-report.txt` records every measurement: E0-1a pins (MDK
`cgka-engine`/`cgka-traits`/`storage-sqlite`/`marmot-forensics`/`media-store`/
`fs-private`, openmls 0.10.0-rc.1, sqlcipher-src 4.20.0, nostr 0.45.7), E0-1b
closure (200 crates, no tokio), E0-2a/2b/2c, E0-3 (epoch cutoff 1000 ms),
E0-4a–4d, E0-4e (15 kills in the recorded run; PASS epoch=7,
30 + 24 messages exactly once), E0-5 (10 blobs scanned), E0-6 (n=2/32/100:
KeyPackage 448 B, Welcome 1185/11537/34529 B, all fit the 62 686 B I2CP
payload).


## Rows
| Row | Result | Measured / observed |
|---|---|---|
| E0-1a pins | PASS | MDK packages `cgka-engine`, `cgka-traits`, `storage-sqlite`, `marmot-forensics`, `media-store`, `fs-private`, all `tag=v0.23.0#64d29df9…`; `openmls` 0.10.0-rc.1 at `d8f4c85c`; one `libsqlite3-sys` (rusqlite `0f1ab739`), `sqlcipher-src` 4.20.0 (SQLite 3.54.1); one `nostr` (0.45.7 at `4904ffb8`, the MDK revision — the core moved to it from 0.44 crates.io) |
| E0-1c fork (added 2026-12-16, ADR-022) | PASS (`build-core` run 49757417238, commit `3f34c5d`) | the six MDK packages from `kidulinim/mdk?tag=v0.23.0-inim.2#64f6d470…`, none upstream; in the fork checkout `HEAD~2` is `64d29df9` (v0.23.0) and the two commits are exactly `docs/patches/mdk/0001-witness-completeness.patch` (41 538 diff bytes) and `0002-own-sender-ratchet-after-rebuild.patch` (12 111 diff bytes), one each; first checked on `v0.23.0-inim.1` (0001 alone) |
| E0-1b closure | PASS | no transport/relay/session/app/observability crate anywhere in `Cargo.lock`; `inim-mls` normal closure 200 crates, no `tokio` |
| E0-2a 1:1 | PASS | Welcome over the bus, join, 3 messages each way, once each, authors = x-only keys; equal epochs and exporter secrets; engine DBs are SQLCipher and refuse another root key |
| E0-2b invite/remove | PASS (2nd run) | Welcome released only after the commit's first ACK; Carol learns her removal (`LocalGroupCopyTerminated`, involuntary); a forced copy of the next-epoch message gives her `LocalState{Removed}`, Bob reads it |
| E0-2c identity | PASS | every roster member id = the x-only key of the Nostr secret that signed its proof; a proof request for another account is refused |
| E0-3 concurrent commits | PASS | Alice and Bob rename in epoch 1 unseen; Carol gets Bob's first, the others cross; all three at epoch 2 with name "from bob", equal exporter secrets, no `GroupUnrecoverable`; messages from each read by the others; the engine's cutoff is 1 000 ms |
| E0-4a restart after ingest | PASS | message projected once after restart from the engine's durable event outbox; the repeated frame → `Ignored{Duplicate}`; a re-delivered commit does not move the epoch |
| E0-4b crash before freeze | PASS | `PendingCommitRecovered`, epoch back, nothing transmitted, no fanout; a new commit converges |
| E0-4c crash after freeze + send | PASS | pending commit **kept** across restart; re-send has the same transport id and identical bytes; Bob's duplicate is a no-op; fanout finished on the ACK |
| E0-4d frozen app message | PASS | sent on resume, projected once |
| E0-4e SIGKILL | PASS (after the H5 fix) | 15 kills during the workload (6 timed from spawn, 9 after H4), 60 steps, 6 renames; 30 + 24 messages exactly once; epochs and exporters equal; final name `r59`; repeat projections 0–2 per run (H3 idempotency exercised), `PendingCommitRecovered` 0–1 (H4 exercised). Exploratory: 3 seeds × 50 kills × 200 steps, all PASS |
| E0-5 no Nostr routing | PASS | components present in every group: `0x0001` (component list), `0x8001` (group profile), `0x8003` (admin policy), `0x800c` (lifecycle) — never `0x8004`, `0x8002`, `0x8006`, `0x8007`; no URL scheme in any KeyPackage, Welcome, commit or message |
| E0-6 sizes | PASS (recorded) | table below |

### E0-6 sizes (bytes) and times on the reference machine

| Members | KeyPackage | Founding Welcome (max) | All founding Welcomes | 10-byte message | Invite-one commit | Its Welcome | Founding time |
|---|---|---|---|---|---|---|---|
| 2 | 448 | 1 185 | 1 185 | 352 | 1 121 | 1 589 | 15 ms |
| 32 | 448 | 11 537 | 357 647 | 352 | 3 721 | 11 941 | 58 ms |
| 100 | 448 | 34 529 | 3 418 371 | 352 | 9 333 | 34 865 | 214 ms |

A Welcome grows by ≈ 340 B per member (it carries the ratchet tree): one I2CP
payload (62 686 B, F-9) holds it up to about **180 members**. Tier A (≤ 32)
fits in one datagram as far as size goes (E-10 decides the practical size);
larger groups need fragmented Welcome delivery. Founding a 100-member group
sends 3.4 MB of Welcomes from the founder.

## Defects found and fixed (all in INIM's host code, none in the engine)

1. **Commit recipients** (E0-2b, first run): the host took recipients from the
   engine's *projected* roster, which right after `send(RemoveMembers)`
   already lacks the member being removed — so the removed member never got
   the commit. Fix: recipients are the **committed** roster of the epoch the
   commit is built on.
2. **Queued sends** (E0-4e, first runs): `send(AppMessage)` may return
   `Queued` while a convergence is pending; the engine releases it later from
   `advance_convergence`. The host must (a) freeze released messages, (b)
   name the queued intent in the fanout (`regenerated_queued_intent_for_message`
   → `set_queued_intent`) and retire it on the first ACK
   (`confirm_queued_outbound_intent`), and (c) **keep a wakeup armed** while
   queued intents remain, a cutoff is pending, a SelfRemove auto-commit is
   scheduled or a leave step is owed — the engine bounds each call's background
   work to 500 ms and can return before the queue is drained. Without (c) a
   run ended with 20 of Bob's messages still queued. Also published now: the
   engine's own commits and proposals (`drain_auto_publish`,
   `drain_auto_proposals`). This is **H5**, added to the contract.
3. The row E0-4e was first counted with kills that landed after the workload
   had finished (the run then proved nothing about it); it now counts only
   kills during the workload and ties kill times to the child's H4 marker.
   Stricter than the matrix text, not weaker.

## Findings for the spec and the ADRs

- **Host contract H1–H5** (spec §6.7, ADR-007, ADR-021): freeze before send;
  confirm on the first recipient ACK (not "all reachable members", which would
  block a sender's own commit until every member is online); ACK after
  ingest and project idempotently; restart = hydrate + resume + owed Welcomes
  + pending events; scheduler duties.
- **Logical message id**: the Marmot app event id is a hash of (author,
  `created_at`, kind, tags, content); fixing `created_at` when the user sends
  makes a re-send after a crash the same logical message.
- **SQLCipher memory security** is on in the engine (MDK production default:
  mlock and wipe of all SQLite memory, process-wide, one global lock). New
  engine database ≈ 1.6 s (migrations; once per profile), reopen ≈ 60 ms.
  Parallel opens are slower than serial. On Android the mlock budget is
  64 KiB (API 34+), so locking is best effort; MDK logs one warning.
- **Marmot spec revision**: MDK does not state which spec commit a tag
  implements. Reading base recorded: `487afcd1a8e3…` (last spec commit before
  the tag, 2026-12-09 11:27 UTC).
- **App-owned component range**: ids ≥ `0xF000` are never assigned by the
  protocol (`APP_OWNED_APP_COMPONENT_ID_START`), so INIM's I2P routing
  component for hubs (ADR-020, spec §6.6) takes one there without upstream
  allocation.
- **Crates the engine brings**: `marmot-forensics` (opt-in recorder; INIM
  installs none), `media-store` (local encrypted attachment files; no
  network), `fs-private` (private file creation). None does network I/O.
- **Toolchain**: workspace on 1.97.1 (`crates/rust-toolchain.toml`); the
  engine-free crates still build on 1.90 (msrv job).

## Commands

```
cd crates
cargo test -p inim-mls -- --test-threads=1 --nocapture        # all rows
INIM_E0_STEPS=200 INIM_E0_KILLS=50 INIM_E0_SEED=777 \
  cargo test -p inim-mls --test e0_4_kill -- --nocapture       # exploratory
```

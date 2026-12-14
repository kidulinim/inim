# ADR-004: Commit ordering and fork recovery

Status: **accepted** (2026-12-14) — the engine's convergence, unmodified;
INIM's CR-1…CR-4 withdrawn (spec v0.12 §6.7). Verified by E-0 locally and by the CI run of record [49204527254](
https://github.com/kidulinim/inim/actions/runs/49204527254); Phase 3 repeats it over real frames.

## Context
MLS needs one agreed commit order per epoch. INIM has no delivery service
(spec §6.7). Until v0.11 INIM planned its own rules: CR-1 admins only, CR-2
hold before merge until every reachable member ACKs, CR-3 lowest commit hash
wins, CR-4 ACK carries epoch + authenticator, FORKED on mismatch.

## Decision
The pinned engine (ADR-001, MDK `v0.23.0`) implements commit ordering as part
of Marmot v2, and INIM uses it as it is:

- **Publish-before-apply**: a local commit is staged, published, and applied
  only after the host confirms publication. INIM confirms on the **first
  recipient's transport ACK** (contract H2, ADR-007); the other recipients
  get the identical bytes from the frozen fanout until they ACK or leave.
  CR-2's "every reachable member" is dropped: it blocks a sender's own commit
  until every member is online, and the engine does not need it.
- **Distributed convergence**: commits for the same epoch are collected for a
  cutoff window (1 000 ms observed at `v0.23.0`) and every honest client that
  receives the same valid messages selects the same canonical branch,
  whatever the arrival order. Losing branches are recovered by the engine.
  CR-3 is replaced by the engine's selection rule.
- **Admins**: the Marmot admin-policy component (`0x8003`); in 1:1 groups
  both parties are admins. CR-1 is replaced by it.
- **Visibility** (CR-4 kept as a UI rule): engine states `Recovering` /
  `Unrecoverable` (`GroupUnrecoverable` event) show as group status
  `FORKED`; sending stops; the user or agent is notified; nothing is rolled
  back silently. `ACK` frames may carry `(epoch, truncated
  epoch_authenticator)` for early diagnostics.
- **Queued sends**: while a convergence is pending, the engine queues sends
  and releases them after it; the host keeps a wakeup armed (contract H5).
- Engine parameters that bound history are the tag's defaults, recorded in
  `DEPENDENCIES.md`; changed only by an ADR.

## Verification
- E0-3: two admins commit in the same epoch without seeing each other; the
  commits reach three members in different orders; all three converge on the
  same epoch, name and exporter secret with no INIM code beyond delivery and
  advancing. PASS (local, 2026-12-14).
- E0-4b/4c/4e: crash before and after freezing a commit, SIGKILL stress with
  renames every 10 steps. PASS.
- Phase 3 ([p3-results.md](../plans/p3-results.md)): V2 (two admins, same
  epoch, 0–2 s delay, 10 % duplication, 5 seeds) converges on the branch
  of the lower committer, as convergence.md orders it, and no committer
  applies its commit before the first DELIVERED; C1/C2 crash and SIGKILL
  over real frames; V1b (one committer during a 2|3 partition) converges.
- **Open upstream (Phase 3)**: two admins on opposite sides of a partition,
  each confirmed by a member on its side, can stay split after the heal
  (MDK v0.23.0): a pass runs, but the other branch's app messages are
  never counted as witnesses (`Ignored{InvalidEncoding}`), and a rival
  child commit that arrives before its parent is dropped. Matrix row V1 is
  blocked until the engine handles it; reproducers
  `crates/inim-mls/tests/upstream_partition_fork.rs` (engine level) and
  `crates/inim-node/tests/persistence.rs::partition_fork_with_messages_stays_split`
  (p3-results.md, finding 1).

## Group status shown to the user (Phase 3)
Engine lifecycle `Unrecoverable` → **`FORKED`** (sending halts); `Recovering`
→ `recovering` (the engine repairs and queues sends); anything else → `ok`
(`Node::group_status`). A forced `FORKED` for AC-T-17 waits for a way to
reach `Unrecoverable` deliberately.

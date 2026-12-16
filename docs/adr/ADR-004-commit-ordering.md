# ADR-004: Commit ordering and fork recovery

Status: **accepted** (2026-12-14) — the engine's convergence; INIM's
CR-1…CR-4 withdrawn (spec v0.12 §6.7). **Revision 2 (2026-12-16):** the
engine is built from INIM's fork of the same tag with one patch to what
counts as a witness and one to the own sender ratchet after a rebuild
(ADR-022 P-1, P-2); the rules below are unchanged. Verified by E-0 locally and by the CI run of record [49204527254](
https://github.com/kidulinim/inim/actions/runs/49204527254); Phase 3 repeats it over real frames.

## Context
MLS needs one agreed commit order per epoch. INIM has no delivery service
(spec §6.7). Until v0.11 INIM planned its own rules: CR-1 admins only, CR-2
hold before merge until every reachable member ACKs, CR-3 lowest commit hash
wins, CR-4 ACK carries epoch + authenticator, FORKED on mismatch.

## Decision
The pinned engine (ADR-001, MDK `v0.23.0`) implements commit ordering as part
of Marmot v2, and INIM uses it as it is, built from its fork `v0.23.0-inim.2`
(ADR-022):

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
- **Partition forks (Phase 3, fixed in the binding 2026-12-15)**: two
  admins on opposite sides of a partition, each confirmed by a member on
  its side, stayed split after the heal and lost app messages while the
  binding passed raw MLS bytes: the engine's handling of messages from
  branches it has not adopted runs only when the transport layer fails for
  them. Group messages are now wrapped under their epoch's key (ADR-021
  item 1); matrix row V4 (`crates/inim-mls/tests/partition_fork.rs`, 13
  scenarios) and V1 cover it (p3-results.md, finding 1).
- **Own work on the losing branch (Phase 3, 2026-12-15)**: the engine
  decides, the node acts (ADR-021 item 7, p3-binding §12): own messages
  marked, own changes re-issued or reported, a lost invite re-issued with
  fresh KeyPackages, the invitee rejoins on consent (rows G4, P3).
- **Same messages, same branch (revision 2, 2026-12-16; results finding
  9)**: V1 split 1–2 of 20 seeds. Three causes, all fixed: a member removed on
  the selected branch while on a rival one never heard of it (9c: a commit
  keeps the targets of members who left until `sync_window`, row V5); a
  rejoin offer outlived its author's selection (9a: `OFFER_STATE`, row V7);
  the engine counted witnesses by local history (9b: ADR-022, rows V8 and
  E0-1c).

## Group status shown to the user (Phase 3)
Engine lifecycle `Unrecoverable` → **`FORKED`** (sending halts); `Recovering`
→ `recovering` (the engine repairs and queues sends); anything else → `ok`
(`Node::group_status`). A `FORKED` copy is recovered by an admin's
`RecoverMembers` commit over the `RECOVERY` handshake (added 2026-12-16,
ADR-021 item 10, p3-binding §13; AC-T-17, rows V11 and V12: the test forces
`Unrecoverable` by removing a retained anchor).

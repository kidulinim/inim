# ADR-022: INIM's fork of MDK — witness completeness (P-1), own sender ratchet (P-2)

Status: **accepted** (owner decisions 2026-12-16: P-1 of results finding 9; P-2 of results finding 12).
Adapts the pinned engine, which spec v0.12 §1 allows only by ADR.

## Context
Branch selection in MDK compares, per candidate branch, its effective commit
depth (valid depth, plus one when at least two members sent application
messages in one epoch after the fork: the witness quorum), then the quorum,
the witness score and the tie-breaks. The convergence contract says every
honest client that receives the same valid messages selects the same
branch. MDK v0.23.0 breaks it in two places, both found by V1 (results
finding 9b) and reproduced on MDK alone:

1. **A withdrawn witness stops counting where it was delivered.** When a
   reorg withdraws an application message a device had delivered, MDK marks
   it `EpochInvalidated` for good (mdk#965) and no later pass reads it. A
   device that only held the same message deferred still counts it. At equal
   commit depth the quorum then decides differently per device and the group
   stays split. Reproducer: `witness_completeness_same_messages_select_the_same_branch`
   in MDK's own suite with its epoch-sealed peeler (no INIM code); INIM row
   V8 at engine level. MDK already re-reads delivered (`Processed`)
   messages for the score for this very reason
   (`already_delivered_app_ids`: "branch selection would depend on local
   arrival order"); withdrawn ones were missed.
2. **A witness below a candidate's tip is readable only if it came early.**
   A transport seals a group message under the exporter of its sending
   epoch. A device that never held a rival branch reads its traffic through
   candidate peel contexts, and MDK captured only each candidate path's tip.
   A message from an epoch below the tip was readable only if it arrived
   before the next commit on that path. Reproducer:
   `witness_completeness_witnesses_below_a_tip_count_in_any_arrival_order`
   (same messages, two arrival orders: split on v0.23.0).

## Decision
A public repository **github.com/kidulinim/mdk**, not a GitHub fork (no
link to upstream, no sync button): upstream history up to the tag `v0.23.0`
(`64d29df981a28d20c9280ecf49edb779ec225d73`, MIT licence kept), branch
`inim`, first tag **`v0.23.0-inim.1`** = `v0.23.0` plus one commit
(`771562304fbb4eef25ccec136017766222fb63d3`), now **`v0.23.0-inim.2`** =
`v0.23.0` plus that commit and P-2's (`64f6d470c588ad83dfdcf76b6756f1012d3520e8`, below). The first commit is
[docs/patches/mdk/0001-witness-completeness.patch](../patches/mdk/0001-witness-completeness.patch),
kept here for review:

- an application message a reorg withdrew stays a witness of its branch in
  later passes, as a delivered one does: read back for scoring only (never
  delivered again), only at or above the retained anchor and above the
  witness floor; its first withdrawal stands — a later pass never
  withdraws it again, never announces `AppMessageInvalidated` again and never
  rewrites its reason;
- a candidate path's replay keeps the peel context of every epoch it passes
  through, not only the tip (same replay, no extra probe); they are tried
  after the retained anchors, so the device's own lineage is read as before.

INIM's `crates/Cargo.toml` keeps its dependency lines on upstream `v0.23.0`
and maps all six packages of the MDK repository in the build (`cgka-engine`,
`cgka-traits`, `storage-sqlite`, `marmot-forensics`, `fs-private`,
`media-store`) to the fork's tag in `[patch."https://github.com/marmot-protocol/mdk"]`.
Rules, as for the i2pd fork: everything public; a tag never moves; a new fix
is a new tag (`v0.23.0-inim.2`, or `vX-inim.1` on a new MDK tag); the patch
is removed only when MDK ships the same rule and V1 passes on MDK's release.
The issue and patch for MDK are prepared separately; sending them is the
owner's decision.

## P-2: own sender ratchet after a rebuild (results finding 12)
**Context.** MDK applies a switch of the canonical branch by rolling live
state back to a retained anchor and replaying the selected branch
(`apply_openmls_canonicalization_result_with_profile_policy`). Anchors are
taken at each epoch's entry, so a tip rebuilt that way restarts the device's
own application sender ratchet at the epoch's first generation. A device
that sent application messages in an epoch, was moved to another branch at
equal depth by witnesses and came back to the same epoch (same epoch
authenticator) then reused their generations: its next message was refused
by every receiver that had consumed them (`SecretReuseError`, reported as
`Ignored { InvalidEncoding }`) and ACKed by INIM's binding, so the sender saw
it published; one key encrypted two plaintexts (MLS's reuse guard keeps the
AES-GCM nonce apart with high probability, but the key is reused). Found by
V1 (about 1 in 850 seeds), reproduced deterministically on MDK v0.23.0 alone
and on `v0.23.0-inim.1`; no fix found in MDK's master.

**Decision.** A second commit on the fork,
[docs/patches/mdk/0002-own-sender-ratchet-after-rebuild.patch](../patches/mdk/0002-own-sender-ratchet-after-rebuild.patch),
tag `v0.23.0-inim.2` (`64f6d470c588ad83dfdcf76b6756f1012d3520e8`): the apply reports that it rebuilt the tip
from an anchor, and the convergence pass, in the same transaction, moves the
device's own application ratchet past the application messages it already
sent in the rebuilt epoch (own messages are counted by the epoch
authenticator in their send-time stamp; one empty application message per
own message is encrypted and dropped, never sent). Counting can only
overshoot, and a skipped generation is harmless to receivers (far below the
1 000-generation forward limit). With proposals pending in the rebuilt state
nothing can be sent in that epoch until a commit moves to fresh secrets, so
the ratchet is left alone. Handshake messages are plaintext in Marmot
(`PURE_PLAINTEXT_WIRE_FORMAT_POLICY`), so the application ratchet is the
only one concerned.

**Cost.** A count of the epoch's own application rows and one encryption and
signature per own message of that epoch, only on an apply that rewound to an
anchor (a reorg).

## Inputs of branch selection (finding 9, 2d)
What decides whether a received message counts for branch selection, and
whether that depends only on the messages received:

| Input or filter | Where (MDK v0.23.0) | Depends on | With the patch |
|---|---|---|---|
| Graph input states (`Sent`, `Created`, `Retryable`, `ConvergenceDeferred`, `Processed`) | `seed_stored_openmls_graph_inputs`, `seed_convergence_pass_members` | local history: a delivered message a reorg withdrew (`EpochInvalidated`) was dropped | withdrawn applications read back, witness-only |
| Commit inputs exclude own `Sent` commits | `OPENMLS_COMMIT_INPUT_STATES` | received messages: an unpublished own commit has reached no one | unchanged |
| Retained anchor floor `max(base − max_rewind_commits, copy history floor)` | `effective_retained_anchor_epoch` | local state by design: the rewind horizon (5 commits) and MLS forward secrecy (no epoch before the device joined) | unchanged; read-back rows obey it (2a) |
| Witness floor: lowest unresolved commit's source epoch, capped by the tip | `seeded_witness_floor` | received commits: messages at or below it precede every unresolved fork and witness no candidate | unchanged; read-back rows obey it |
| Peel of a rival branch's message | candidate peel contexts (`candidate_branch_peel`) | arrival order: only each candidate's tip was offered | every epoch on each candidate path |
| Candidate cap: 8 paths, ranked by tip epoch then branch id | `candidate_paths_ranked_for_peel` | stored commits only (content-derived) | unchanged |
| Expiry of a witness: 5 epochs below its candidate's tip, also in the epochs the candidates have in common | `attach_app_witnesses` (all candidates of a pass have one root, the oldest rival still kept) | local state: where the device weighed from. A device several commits behind can count a quorum of the common past for the shorter branch alone | unchanged in the engine; the host has a longer branch that lost weighed once more from the tip reached, where no such epoch is left (`Host::weigh_again`, Phase 5 patch 2, p5-results finding 13) |
| Decryption on a branch | MLS replay from the anchor | received messages | unchanged |
| Own messages count on the branch whose epoch authenticator they carry | `PrevalidatedOwnCommits` | send-time stamps (content) | unchanged |
| App retention (`app_message_past_epoch_limit` = `max_past_epochs` = 5) | canonical apply (`BeyondAppRetention`) | canonical tip; not reached on the convergence path under the v1 policy (only with `test-policy-overrides`) | unchanged; a retention withdrawal is announced once |
| Deferred-peel budget (32 live contexts), residence (30 days), caps (8 192 rows, 64 MiB per group) | `MAX_DEFERRED_PEEL_*`, `MAX_PEEL_DEFERRED_*` | local time and load; beyond the rewind horizon and `sync_window`, flood bounds | unchanged |

## Cost
Each pass seeding reads one more indexed range (withdrawn rows of the
retained window); those messages are replayed with the candidates as
delivered ones already are, never delivered or announced again. Candidate
peel derives one exporter per epoch on each captured path (at most 8 paths
of the rewind window) in the replay it already runs; a deferred row tries
them only after the anchors failed (one AEAD attempt each).

## Verification
- MDK suites on the fork (local, 2026-12-16): `cargo nextest run -p
  cgka-engine --features test-policy-overrides,test-crash-hooks` 1 248
  passed (engine, `crash_recovery_sqlite`, `convergence_policy_pin`, unit
  tests); the simulator smoke selection 501 passed and its process canaries
  4 passed; clippy `-D warnings` (default and both test features); fmt; the
  five new tests stressed 5 times. Two of them fail on v0.23.0 (the
  reproducers above); three guard the patch (one `AppMessageInvalidated` per
  message for each withdrawal reason).
- INIM: E0-1c (the fork is v0.23.0 plus exactly the reviewed patches, one
  commit each), V8 (fails on v0.23.0, passes on the fork), V10 (fails on
  `v0.23.0-inim.1`, passes on `v0.23.0-inim.2`), V1.
- P-2 (local, 2026-12-16): `cargo test -p cgka-engine --features
  test-policy-overrides,test-crash-hooks` 1 250 passed (unit 276, engine 951,
  `crash_recovery_sqlite` 22, `convergence_policy_pin` 1); clippy `-D warnings`
  (default and both test features); fmt. The two new tests fail on
  `v0.23.0-inim.1`. The simulator smoke selection was not rerun for P-2: it
  needs MDK's Odin toolchain, not available in this environment.

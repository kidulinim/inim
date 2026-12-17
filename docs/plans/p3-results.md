# Phase 3 — results

Lane L3, branch `l3/phase3-binding`. Design [p3-binding.md](p3-binding.md),
criteria [p3-test-matrix.md](p3-test-matrix.md) (fixed before the first run;
the changes made before the first run are listed there). Register
AC-P3-D01…D09; AC-T-17 and AC-T-22 (added 2026-12-16).

**Status: PASSED.** CI run of record [49811179607](https://github.com/kidulinim/inim/actions/runs/49811179607) (commit `7373a31`, in `main`, 2026-12-16): every row verified, AC-T-17 (V11, V12) and AC-T-22 (X5, X6, X7) included; `build-core` C1–C9 ok, 142 passed, 0 failed, 3 ignored (two child processes; `v1_trace`, a diagnostic run by hand). V1 on CI: 20 seeds, no split, every message reached every member of its epoch once; finding 10: 61 invalidated at the sender, 4 invalidated somewhere but delivered. X6 on CI: OpenMLS `d8f4c85`, its 15 vector tests pass (`X6 ALL OK n=15`). W3: 19 valid frames, 4 fragments, 28 malformed inputs, the Python decoder `ALL OK`. This run is Phase 3's run of record (owner decision 2026-12-15: a run on a commit in `main`).

**Before.** CI run [49757417238](https://github.com/kidulinim/inim/actions/runs/49757417238) (commit `3f34c5d`) verified V1 (D07) and AC-T-16: 138 passed, C1–C8 ok; finding 10: 55 at the sender, 0 delivered. AC-T-17 and AC-T-22 were implemented on 2026-12-16 and passed locally first (141 tests; finding 10: 54 and 3). Finding 13 records what a lost anchor does when the rival commit comes later.

**Earlier.** CI run of record 49467038526 (commit `daf2fa2`): every
row except V1 (open in INIM, finding 9) verified; `build-core` C1-C8 ok,
130 passed, 0 failed, 3 ignored (V1 stays ignored with its reason, finding 9). Local full run 2026-12-14: Rust 1.97.1, 2
cores, `cargo test --workspace --locked --no-fail-fast` — 109 passed, 0
failed, 5 ignored, ≈ 45 min; the `build-core` validator reported `C1-C8
ok`. Since then (no run of record yet): `p2_invalidation` rewritten and
run; B6 and V3 (2026-12-15); the group wrap with B7 and V4 (2026-12-15,
finding 1); G4 and P3 (2026-12-15, finding 8). Full local run 2026-12-15 with all of it: `cargo test
--workspace --all-features --locked --no-fail-fast` — **129 passed, 0
failed, 3 ignored** (two child processes, V1), ≈ 40 min; C1 (every
criterion test named) and C8 (report lines) checked on its logs. Measurements in `p3-report.txt` (CI) / printed with
`--nocapture`.

**The run's commit.** Run 49467038526 ran on `daf2fa2`. The close-out was
amended into that commit, so `main` holds `2b14dd8` instead: `daf2fa2` plus
the close-out text in `README.md`, `docs/PROJECT-STATUS.md` and this file;
`crates/` and the workflows are identical (`git diff --stat daf2fa2 2b14dd8`).
The tag `evidence/p3-daf2fa2` keeps `daf2fa2` and its evidence
(`runs/daf2fa2…/core/` in `ci-evidence`) reachable. Owner decision
2026-12-15: the record stands; at the D07 close-out the run of record of
Phase 3 moves to that run, which is on a commit in `main`.

## Rows

| Row | Test | Local | Measurement |
|---|---|---|---|
| W1 | `w1_codec` | PASS | every frame type round-trips in canonical form; all refusal categories hit |
| W2 | `w2_fragments` | PASS | largest unfragmented body 6 539 B, fragment body 6 531 B, 64-fragment maximum 417 984 B; limits 8 / 4 MiB / 120 s hold |
| W3 | `w3_vectors` | PASS | `wire.v1.json`: 13 valid frames, a 20 000-byte body in 4 fragments, 21 malformed inputs; the independent Python decoder agrees on all (`ALL OK`) |
| W4 | `w4_decoder_fuzz` | PASS | 200 000 inputs, ≈ 10 500 decoded, all canonical, no panic |
| B1 | `b1_event_mapping` | PASS | Welcome and group message cross as `EVENT`; recomputed ids equal the sender's fanout id; a mismatched 2-fragment body dropped without DELIVERED |
| B2 | `b2_size_discipline` | PASS | a 6 572-byte unit refused inside the node; a 200 000-byte message in 31 fragments; 300 000 B refused (`frame_too_large`); **G0 holds in every test** (largest datagram 6 571 B) |
| B3 | `b3_allowlist` | PASS | frames from a stranger dropped before parsing, nothing answered, nothing reached the engine |
| B4 | `b4_ack_levels` | PASS | commit in 2 fragments: RECEIVED per fragment, not confirmed while DELIVERED was lost (canonical epoch unchanged, `PendingPublish`), confirmed on the first DELIVERED; no DELIVERED before ingest returned |
| B5 | `b5_retry_policy` | PASS | delays 2.9, 5.0, 12.9, 23.9, 40.4, 83.5, 165.5, 324.5, 600, 600 s (the jitter follows the frame id, so each run differs inside ±20 %); D3/D2 alternating; identical bytes; cold peer at 1 s one way: units 200 ms apart; at 30 ms: second unit on the first ACK (60 ms), then warm; warm: one burst; selective resend of the lost fragment only |
| B6 | `link::tests::retries_in_send_order_after_silence` | PASS | 10 min of silence: every retry of the newer frame left in the same burst right after the older one's; the peer heard: both left at once, older first; a frame sent 2 s before the peer was heard was not resent |
| B7 | `b7_group_wrap` | PASS | group message body = MLS + 28 B (nonce, tag); opens under the epoch key to the MLS bytes the receiver ingested (history row id = their SHA-256); reproducible; refused under the next epoch's key |
| K1 | `k1_fetch` | PASS | 448 B KeyPackage of the responder's npub, Current profile, components `0x0001 0x8001 0x8003 0x8009 0x800c` |
| K2 | `k2_per_peer` | PASS | two peers, two KeyPackages; same request id → same KeyPackage; requests 3 and 4 → the newest unconsumed (2 per peer); every `KP_RESP` only to its peer |
| K3 | `k3_invalid_refused` | PASS | KeyPackage of another npub and tampered bytes refused (`kp_invalid`), op failed after 6, no group. A KeyPackage with a proof by another key: **the engine refuses to build one** (its builder checks the proof), so this forgery cannot be produced; the test keeps the attempt |
| K4 | `k4_consumed` | PASS | after the join the invitee's engine no longer holds the KeyPackage and `kp_issued` is consumed — see finding 2 |
| G1 | `g1_one_to_one` | PASS | KP exchange, create, Welcome, join, DELIVERED; 5 + 5 messages each once, right author; snapshots equal |
| G2 | `g2_group_lifecycle` | PASS | 5 nodes, epochs 1→4 (invite 2, rename, remove 1); 17 messages, each once to every member of its epoch; the removed member holds nothing of epoch ≥ 4 |
| G3 | `g3_fragmented_welcome` | PASS | Welcome 34 528 B for 99 invitees in 6 fragments; fragment 2 dropped once and resent alone |
| G4 | `g4_superseded_invite_and_rejoin` | PASS | Alice: `GroupProfile` → `Conflict`, `Invite` → `ReinviteRequired` → (fresh KeyPackage from Erin over `KP_FETCH`) `Reissued`; Erin: one rejoin offer from Alice, her copy unchanged until consent; after `confirm_rejoin` all five on "from bob 3" (epoch 5), Erin's message reached all; 5 of 5 runs |
| P1 | `p1_two_databases` | PASS | both databases SQLCipher with HKDF keys; INIM tables share nothing with the engine's 221; clean restart keeps groups, peers, issued KeyPackages, messages, profiles; messaging continues |
| P2 | `p2_projection` | PASS | 9 payloads to 3 members: one row per MLS message id and per app event id (3 re-sent logical messages stored once); engine outbox empty (`MessageReceived` and `GroupJoined`) |
| P2 (invalidation) | `p2_invalidation` | PASS | Alice cut off from Bob and Dave, Carol reaches everyone: Carol delivers Dave's message on Bob's branch, Alice's branch becomes one commit deeper, Carol moves to it (epoch 3) and her row of Dave's message becomes `invalidated` (`MessageInvalidated` emitted); every commit reaches Carol after its parent (finding 1, case B) |
| P3 | `p3_own_message_on_losing_branch` | PASS | a message sent while the rename was pending was queued, regenerated and given its transport id; Dave's own row of his message on Bob's branch (Alice's deeper branch won) `invalidated`, `MessageInvalidated` with the transport id; the engine held the message `ConvergenceDeferred` and sent no event, so the node reads the record after the branch change; 5 of 5 runs |
| C1 | `c1_restart_boundaries` | PASS | 7 boundaries; 5 messages each once; snapshots equal; fresh messages from all three once |
| C2 | `c2_sigkill_stress` | PASS | 15 SIGKILLs during the workload (steps 5…48; 4 while opening, 11 in the workload), file-backed network; 79 deliveries each exactly once; snapshots equal at epoch 8; fresh messages from all three; largest datagram 6 569 B |
| V1 | `v1_fault_campaign` | PASS | CI run of record 49811179607: 20 seeds, no split, finding 10: 61 at the sender, 4 delivered (49757417238: 55 and 0). 20 consecutive full local runs of 20 seeds on `75e915d` (2026-12-16): no split, no stopped run, every message reached every member of its epoch once; finding 10's numbers per run: invalidated at the sender 50–73, invalidated somewhere but delivered to a final member 0–8. Before: with the group wrap and G4/P3, 6 full runs of 20 seeds — 3 passed every seed, 3 had 1–2 seeds where a rejoined invitee is stranded (finding 9); one earlier run lost one message (seed 1007), which finding 12 explains (a member back in an epoch it had sent in reused its sender-ratchet generations) |
| V1b | `v1b_fault_campaign_one_side` | PASS | 20 seeds × 5 nodes, loss 10 %, dup 10 %, delay 0–2 s, 2\|3 partition 30–120 s, renames by one admin, invite, removal, messages: snapshots equal every time; 712 messages, 1 861 deliveries each exactly once; 8 311 datagrams, 2 211 lost, 1 855 retries (with B6 and the group wrap; with B6 alone: 708, 1 852, 8 296, 2 164, 1 825; before B6: 706, 1 829, 8 860, 2 840, 2 317); no `FORKED` |
| V2 | `v2_concurrent_commits` | PASS | 5 seeds: all members on one branch (the lower committer's, as convergence.md orders); no committer applied its commit before its first DELIVERED |
| V3 | `v3_partition_fork_deeper_branch_merges` | PASS | 5 of 5 runs (20 of 20 with `INIM_P3_V3_RUNS=20`): every member on Bob's deeper branch, Carol's row of Alice's message `invalidated`; before the group wrap it needed the retry order (B6): 1 of 10 without it |
| V4 | `partition_fork.rs` (13), `partition_fork_with_messages_merges` | PASS | engine level, 2\|2 partition fork: messages on both branches, on either tie-break side, on the winning branch before the switch, child commit before parent (with a pass between, and at node timing): all merge and keep every message of the winning branch; 8 controls; through the node with messages on both branches: merged (finding 1) |
| V5 | `v5_removed_member_on_a_rival_branch_hears_its_removal` | PASS | a, b, c at epoch 4 on "A2"; `d` records its removal, its row of its post on Bob's branch `invalidated`; settled. Without the change (finding 9c): `d` never learns it was removed, its row stays `sent`, Alice abandoned 3 targets |
| V6 | `v6_policy_refusal_pauses_commits_and_ends_messages` | PASS | status 5 after m0: 1 (2 in all); `d` stuck at epoch 1 while a, b, c reached 3; Alice's rename target to `d` `Attempting`, 1 attempt, unchanged while paused; 1:1 send and rename `AccessRevoked`, epoch unchanged; after `allow`: all at epoch 3, `d` holds neither m0 nor m1, holds m2; b, c hold m0 and m1; the paused target still owed 1 h before `sync_window`, ended after it |
| V7 | `v7_rejoin_offer_follows_its_author` | PASS | at the offer Alice on "from bob 3", Erin on "from alice"; query with Alice unreachable `Unconfirmed`, then `Current`; after Carol's three renames all five on "from carol 3" (epoch 6); the offer no longer listed, one `RejoinOfferChanged` (false), query `Withdrawn`, consent `offer_withdrawn`, a late older state changes nothing; Erin's message reached 4 of 4. Before the change (seed 1012's mechanism): consent succeeded and stranded Erin — her message reached 0 of 4 |
| V8 | `witness_completeness.rs`, `v8_same_messages_select_the_same_branch` | PASS | after the heal all four on "B3" (epoch 4); on MDK v0.23.0 `d` stays on "A2" (epoch 3) for good (finding 9b) |
| V9 | `v9_removed_member_gets_the_ack_of_its_regenerated_message` | PASS | `d` removed before the ACKs of its regenerated message; one fanout still names the deleted queued intent; the ACKs fail no node call; settled, `d`'s message reached a and b, a and b at epoch 3. Before the fix (finding 11): `Host(Engine(Storage(NotFound)))` at the ACK |
| V10 | `own_ratchet.rs`, `v10_a_member_back_in_an_epoch_it_sent_in_is_heard` | PASS | `d` moved to "A1", came back to "B1" at epoch 2; `b` heard `d`'s first, second and third message; nothing refused. On `v0.23.0-inim.1` (finding 12): the second is refused `Ignored { InvalidEncoding }`, the third arrives |
| V11 | `recovery.rs`, `v11_forked_member_halts_and_recovers` | PASS | Carol `FORKED` 16 steps (CI; 6 locally) after losing the anchor of epoch 1 (halted at epoch 2): `send_text` and `rename` refused (`group_forked`), the engine refuses (`GroupUnrecoverableRepairRequired`), no fanout staged; her epoch unchanged while Dave posted and Alice renamed; still `FORKED` after a restart and told again; recovered by Bob with 1 `RecoverMembers` commit (2 recovery sends, 1 grant); 4 messages each reached the 3 others once; snapshots equal at epoch 4 |
| V12 | `recovery.rs`, `v12_recovery_refused_for_a_healthy_copy` | PASS | a request for another member's leaf refused, a forged grant refused, a request to a non-admin refused, the healthy member's engine signs no grant; 0 recovery commits, epoch 1 everywhere, snapshots equal |
| X1 | `x1_bip340` | PASS | 19 vectors: 8 signatures reproduced with the given aux randomness, 19 verifications as expected (k256) |
| X2 | `x2_marmot_app_event` | PASS | kind-1210 example → `126e4707…1f52` (MDK and the canonical preimage); a profile.update app event crossed the engine unchanged |
| X3 | `x3_mdk_vectors` | PASS | `current-profile-required-set/v1` over the binding: outcomes as expected; required set `0x0006`, `0x0008`, `0x8003`, `0x8009` present; the other 33 vectors listed (27 legacy profile, 6 account devices) |
| X4 | `x4_no_relay_list` | PASS | no `0x8004` in INIM KeyPackages; an engine with Nostr routing cannot found a group requiring `0x8004` with an INIM member; no frame of any test carries a URL scheme |
| X5 | `x5_account_proof_vector` | PASS | Marmot `487afcd1` account-proof v2 vector: serialization, event id `b7e9a15d…af6b`, INIM's signature and the 104-byte component byte for byte; 3 changed inputs refused |
| X6 | `crates/ci/mls-vectors.sh` | PASS | OpenMLS `d8f4c85` (CI step `MLS interop vectors`, `X6 ALL OK n=15`): 15 vector tests (messages, Welcome, passive client, message protection, key schedule, secret tree, tree operations, …) pass for suite `0x0001` |
| X7 | `x7_inim_objects_are_marmot_objects` | PASS | KeyPackage 448 B (suite `0x0001`, leaf and package signatures valid, `0x8009` proof valid by the v2 rules, components `0x0001`, `0x8001`, `0x8003`, `0x8009`, `0x800c`; last resort); Welcome 1 183 B with one secret, for its KeyPackageRef; commit 188 B `public_message`; application message 365 B `private_message`; every object read to its last byte |
| F1 | `f1_validation` | PASS | valid kept; tampered signature/content, wrong author, > 2 048 B, non-JSON, over-long fields refused; extra fields dropped; over MLS at Bob: 1 + 1 + 1 + 1 refused, 2 not newer |
| F2 | `f2_distribution` | PASS | sent after the 1:1 is established and on change, into groups; newest kept; survives restart |
| F3 | `f3_display` | PASS | petname wins; "Sam (unverified)" with two different fingerprints |
| F4 | `f4_import` | PASS | pasted kind 0 of the own npub kept with its signature; editing re-signs; another npub's refused |

## Findings

1. **A fork across a partition stayed split — INIM's binding, fixed
   2026-12-15.** Four members, partition {alice, carol} | {bob, dave}; the
   two admins each rename in the same epoch; each commit is confirmed by
   the member on its side and applied. With the binding as first written
   (raw MLS bytes in `EVENT`), after the heal: (A) an app message of the
   other branch came back `Ignored{InvalidEncoding}` (a redelivery a
   `Duplicate`), so it never counted as a witness and was lost at a member
   that later moved to its branch, and the group could stay split; (B) a
   child commit of a deeper rival branch that arrived before its parent was
   dropped, and the group stayed split. The cause is ours, not the
   engine's: MDK's `TransportPeeler` contract requires the transport to
   wrap a group message under its epoch's key, so that a message of an
   epoch or branch the receiver has not adopted fails to peel; the engine
   then keeps it (`TransportDeferred`, a `PeelDeferred` row) and tries it
   against its candidate branches. Marmot's Nostr binding does this; INIM's
   pass-through peeler skipped it. Fix (ADR-021 item 1): a group message is
   `nonce ‖ ChaCha20-Poly1305` under `MLS-Exporter("marmot", "group-event",
   32)` (+28 B). The engine-level scenarios
   (`crates/inim-mls/tests/partition_fork.rs`, V4) all pass: 5 that failed
   before (`a_*`, `b_*`) and 8 controls; through the node
   `partition_fork_with_messages_merges`. An MDK issue drafted on
   2026-12-14 was withdrawn, and the wording of 2026-12-14 ("never merges;
   no convergence pass runs", then "an engine defect") is withdrawn. With
   the wrap a message of a later epoch is also `TransportDeferred`, which
   the engine retains durably (up to 32 epochs or 30 days); H3 now ACKs it
   (a relay holds what it cannot read) and no longer ACKs
   `ResourceRefused` (not retained). The retry order to a silent peer (B6,
   2026-12-15) was first added against case B; it stays for its own sake:
   fewer retries to an absent peer (V1b: 1 825 retries instead of 2 317, the same faults and seeds)
   and frames in send order when the peer is back.
2. **The engine's KeyPackages are last-resort.** `fresh_key_package` builds
   last-resort KeyPackages, which OpenMLS keeps after a Welcome consumes
   them; so the issuer deletes the one a joined Welcome names (its
   KeyPackageRef is in the Welcome's group secrets). Spec §6.4 and ADR-021
   corrected.
3. **`MessageReceived.message_id` is the MLS message id**, SHA-256 of the MLS
   bytes, not the binding's transport id. `messages.message_id` stores it
   (it is the same on every member whatever the binding).
4. **Messages before the join.** With delay and loss an app message of the
   invite epoch can reach the invitee before its Welcome; the engine
   answers `Ignored{UnknownGroup}`. Acknowledging that lost the message
   (V1b found it); the node now leaves it unacknowledged and the sender's
   retry delivers it after the join.
5. **A second commit while one is pending is refused** by the engine
   (`InvalidTransition … requires Stable`), not queued. The node passes the
   refusal to the caller; V1b's workload retries. Queueing user commits in
   the node is a Phase 5/6 item.
6. **The engine's `epoch()` already shows a staged commit's epoch**; the
   canonical epoch is the conformance snapshot's. B4 and V2 use the
   snapshot.
7. The `ACK` diagnostic works: in the partition fork every member counts
   `epoch_mismatch` for the other side's DELIVERED — the divergence is
   visible at once (finding 1).

8. **Own work superseded by branch selection — done in INIM
   (2026-12-15).** The engine decides and reports, the node acts, as MDK's
   own runtime does (p3-binding §12): own messages off the selected branch
   are marked from the engine's record (by the transport id each own row
   now keeps; the engine sends no event until the loss is terminal);
   superseded own changes go through `reissue_superseded_own_commit`, a lost
   invite is re-issued with fresh KeyPackages over `KP_FETCH`; the invitee
   whose copy came from the lost invite gets a rejoin offer and keeps its
   copy until the user consents (`confirm_rejoin`); a Welcome ACK after its
   invite lost changes nothing (it crashed the node before). Rows G4, P3.
9. **V1 split 1–2 of 20 seeds — three causes, fixed (2026-12-16).** The
   description above (a stranded rejoined copy) was wrong: a trace of every
   member's selected branch over time (`v1_trace`, kept as an ignored
   diagnostic test) on 120 unbiased runs found three mechanisms, none of
   them a stranded copy (91 clean, 21 legitimate rejoin offers, 7 cases of
   9a, 1 of 9b; targeted runs of seeds 1007 and 1014 found more of each):
   - **9a, a stale rejoin offer (≈ 6 % of runs).** The offer's author left
     the branch the offer came from (later witnesses turned selection back),
     the invitee's own copy was on the selected branch again, and consenting
     to the offer replaced it with a copy that was not (seed 1012). MDK
     cannot withdraw a delivered Welcome. Fixed in the binding: frame
     `OFFER_STATE` — the author tells the invitee when the commit its Welcome
     came from moves on or off its selected branch; the invitee hides a
     withdrawn offer, refuses consent to it and asks the author before
     consenting (ADR-021 item 9, p3-binding §12, row V7).
   - **9b, a split at equal depth (≈ 1 %).** The engine counted witnesses by
     local history: an application message a device had delivered stopped
     counting when a reorg withdrew it, while a device that only held it
     deferred still counted it; at equal commit depth the quorum decided
     differently per device, for good. Reproduced on MDK alone (its own
     suite and epoch-sealed peeler); a second history dependency of the same
     kind (a rival branch's witnesses below its tip, readable only if they
     arrived early) was found with it. Fixed in INIM's fork of MDK
     `v0.23.0-inim.1` (ADR-022, rows V8 and E0-1c); the issue for MDK is
     prepared, sending it is the owner's decision.
   - **9c, a removed member never told.** A member that sat on a rival
     branch while it was removed on the selected one heard nothing: the node
     abandoned a commit's targets of members who left the roster, so its own
     removal never reached it, it believed itself a member, and its own
     message there stayed `sent`. Fixed in the binding: a commit keeps those
     targets until `sync_window` (ADR-021 item 5, row V5).
   With the three fixes no V1 run split (13 full local runs, 260 seeds), but
   run 13 stopped at seed 1003 on an engine `Storage(NotFound)` — finding 11,
   fixed; then 19 of 20 full runs were clean and one lost a message — finding
   12, an MDK defect, fixed in INIM's fork. After both fixes, 20 consecutive
   full local V1 runs (400 seeds, 2026-12-16, commit `75e915d`; an optimized
   test build — INIM's crates at opt-level 3, as the dependencies already
   are; CI runs the debug build; runs 11 and 12 were cut short by an
   environment restart, not by a failure, and run again): none split, none
   stopped, every message reached every member of its epoch once.
   Finding 10's numbers per run (not criteria): invalidated at the sender
   50–73, invalidated somewhere but delivered to a member of the final
   group 0–8.
10. **A member that returns to a branch does not see again what it had
    delivered there (open, not a criterion).** MDK withdraws a delivered
    application message for good when a reorg moves the member off its
    branch (mdk#965); if selection turns back, the member does not deliver
    it again, while the others on that branch have it — a hole in that
    member's history. INIM's own rows come back (`MessageRestored`); received
    ones do not. V1's exactly-once check leaves out every message
    invalidated at any member, so it does not see this; its report now gives
    two numbers (not criteria): messages invalidated at their sender, and
    messages invalidated somewhere but delivered to a member of the final
    group (this finding's signature). The issue for MDK proposes, as an
    option, a "restored" event where the engine already notices it
    (`handle_app_message`, the already-delivered message the selected branch
    decrypts again); it changes what delivery means, so it is a separate
    decision.
11. **A removed member's node failed on the ACK of its own regenerated
    message (fixed, row V9).** V1's local run 13 stopped at seed 1003:
    `run: Host(Engine(Storage(NotFound)))`. A message the engine queued
    behind a pending change and regenerated from its queued intent names
    that intent in its fanout; H2 retired the intent on the first ACK with
    `confirm_queued_outbound_intent`. Applying the local member's removal,
    MDK deletes every queued intent of the group
    (`prepare_local_group_termination`) but keeps the fanouts, so the first
    ACK of such a message at the removed member deleted a missing row and
    the node call failed. 9c made a removed member reliably apply its
    removal, which exposed it (V1 did not count errors while it was
    ignored). Fixed in the host: the intent is retired with MDK's idempotent
    `retire_drained_queued_intent`, as MDK's own session does (mdk#2332),
    once the message is resolved (an ACK, or every target refused for good),
    and at restart (H4); spec §6.7 H2 and ADR-007 say so. V9 (3 s per
    datagram, no loss, duplication or jitter: the removal reaches the member
    after its regenerated message went out and before that message's ACKs)
    fails before the fix with the same error and passes after it.
12. **A member back in an epoch it had sent in reused its sender-ratchet
    generations (MDK; fixed in INIM's fork, row V10).** After finding 11's
    fix, 19 of 20 full V1 runs were clean; in one (seed 1007) a member's
    message reached no one, and diagnostic hunts caught it twice more (about
    1 in 850 seeds). Every receiver refused it at ingest
    (`Ignored { InvalidEncoding }`) and ACKed it, so the sender saw it
    published, and the sender's next message arrived. The sender had sent in
    an epoch of one branch, been moved to the other branch at equal depth by
    witnesses, and come back to the same epoch when its first branch reached
    the quorum too. MDK applies such a switch by rolling live state back to a
    retained anchor and replaying the selected branch; anchors are taken at
    each epoch's entry, so the rebuilt tip restarted the device's own
    application sender ratchet and its next message reused a generation the
    receivers had consumed (OpenMLS `SecretReuseError`): one key encrypted
    two plaintexts (MLS's reuse guard keeps the AES-GCM nonces apart with high
    probability; the key is still used twice). Reproduced deterministically
    on MDK v0.23.0 alone (five members) and on `v0.23.0-inim.1`; no fix found
    in MDK's master. Fixed in INIM's fork `v0.23.0-inim.2` (ADR-022 P-2,
    `docs/patches/mdk/0002-own-sender-ratchet-after-rebuild.patch`, owner
    decision 2026-12-16): after an apply that rebuilt the tip from an anchor,
    the engine moves its own application ratchet past the application
    messages it already sent in that epoch. MDK tests `own_ratchet_*` fail on
    `v0.23.0-inim.1` and pass on `v0.23.0-inim.2`; INIM row V10 at engine
    level. The issue for MDK is prepared; sending it is the owner's decision.
    Note for the harness: the engine's in-process budgets run on real
    monotonic time while the simulation's network and convergence clock are
    virtual, so V1 depends on machine speed as well as on MLS randomness;
    both rare failures above surfaced only over hundreds of seeds.
13. **A lost anchor before the rival commit arrives defers that commit
    (observed 2026-12-16 while writing V11; open, not a criterion).** The
    rival commit of a fork is sealed under its epoch's key (ADR-021 item 1,
    as Marmot's transports seal); a member that has lost the retained
    anchor of that epoch before the commit arrives cannot open it, so its
    engine keeps it (`TransportDeferred`) and the member stays on its own
    branch without reaching `Unrecoverable` (in the probe: Carol on "A" at
    epoch 2, the others on "B" at epoch 2, all `ok`); the split is visible
    only through the ACK diagnostics (spec §6.7). Lost after the commit arrived (V11's
    case), the anchor's absence is found by convergence and the copy halts.
    MDK's Nostr transport seals the same way. A member whose history is
    lost that way needs a new invite (or Phase 8 catch-up).
14. **A group the engine scheduled again during an advance was not woken
    (fixed in the host, row V13; found 2026-12-17).** CI run 50075422766
    (commit `48492ba`, Phase 4 WP1; nothing of Phase 3 changed) failed V1 at
    seed 1016: `e missing s1016 m30 c`. In that campaign's variant Erin (`e`)
    joined on the branch that lost and held a rejoin offer while the others
    went on; every message to her then arrived as `TransportDeferred` (her
    copy could not open it) and she ACKed it, as she must — her engine keeps
    the row. After her consent the engine applied the deferred removal of
    `d` and opened the deferred messages of that epoch in background slices
    of 500 ms on its monotonic clock (real time, not the simulation's). A
    slice that runs out puts its group back into the engine's pending set.
    The host drained that set only before calling the engine, so a group
    put back during the call stayed there with no wake: the node went idle
    with rows unopened, and in a quiet group they would wait for its next
    commit or message. Not reproduced in about 260 local V1 campaigns at
    normal speed; with every engine's clock slowed to 60 ms per reading the
    first rejoin campaign of seed 1016 lost exactly `s1016 m30 c`. Fixed in
    `Host::advance`: it drains the pending set again after the call and,
    when the group is in it, wakes the group again within `QUEUE_POLL_MS`
    (200 ms); spec §6.7 H5 says so. V13 makes it deterministic (Erin's
    engine alone gets the slow clock): 11 of 12 messages missing before the
    fix with the network settled, all 12 once after it. The slow clock is a
    simulator knob (`NodeOptions::monotonic`, `SimNet::slow_engine`); V1
    itself keeps the system clock, which is how the defect showed.
    Verified in CI run 50139658594 (commit `27eb5b6`, `core` C1–C9 ok): V13
    passed (12 messages deferred at Erin, her copy at epoch 5, none
    missing), V1 passed on all 20 seeds (four with a rejoin: 1001, 1003,
    1012, 1018) and V1b on all 20; the fault suite took 612 s.

## Not done in Phase 3 (by design)
Enrollment, Cards, real I2CP (Phase 4); `SYNC_*` catch-up (Phase 8);
queueing of user commits; reconciling an own
sent row lost in the crash window between freeze and row (ADR-007).

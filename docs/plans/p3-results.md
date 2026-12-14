# Phase 3 — results

Lane L3, branch `l3/phase3-binding`. Design [p3-binding.md](p3-binding.md),
criteria [p3-test-matrix.md](p3-test-matrix.md) (fixed before the first run;
the changes made before the first run are listed there). Register
AC-P3-D01…D09.

**Status: local run PASS for every row except V1 (blocked upstream); CI run
of record pending.** Local full run 2026-12-14: Rust 1.97.1, 2 cores,
`cargo test --workspace --locked --no-fail-fast` — **109 passed, 0 failed, 5
ignored** (two child processes, V1, `p2_invalidation`, the upstream
reproducer), ≈ 45 min; the `build-core` validator reports `C1-C8 ok` on
these logs. Correction the same day (finding 1 restated after an
engine-level reproducer): `p2_invalidation` rewritten and no longer
ignored, local PASS (6 of 6 runs). 2026-12-15: B6 and V3 added with the
retry order to a silent peer; `cargo test -p inim-node --all-features
--locked` 30 passed, 0 failed (the workspace now has 112 tests, MIN_TESTS
111), plus the ignored engine-level reproducer in `inim-mls`. Measurements in `p3-report.txt` (CI) / printed with
`--nocapture`.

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
| K1 | `k1_fetch` | PASS | 448 B KeyPackage of the responder's npub, Current profile, components `0x0001 0x8001 0x8003 0x8009 0x800c` |
| K2 | `k2_per_peer` | PASS | two peers, two KeyPackages; same request id → same KeyPackage; requests 3 and 4 → the newest unconsumed (2 per peer); every `KP_RESP` only to its peer |
| K3 | `k3_invalid_refused` | PASS | KeyPackage of another npub and tampered bytes refused (`kp_invalid`), op failed after 6, no group. A KeyPackage with a proof by another key: **the engine refuses to build one** (its builder checks the proof), so this forgery cannot be produced; the test keeps the attempt |
| K4 | `k4_consumed` | PASS | after the join the invitee's engine no longer holds the KeyPackage and `kp_issued` is consumed — see finding 2 |
| G1 | `g1_one_to_one` | PASS | KP exchange, create, Welcome, join, DELIVERED; 5 + 5 messages each once, right author; snapshots equal |
| G2 | `g2_group_lifecycle` | PASS | 5 nodes, epochs 1→4 (invite 2, rename, remove 1); 17 messages, each once to every member of its epoch; the removed member holds nothing of epoch ≥ 4 |
| G3 | `g3_fragmented_welcome` | PASS | Welcome 34 528 B for 99 invitees in 6 fragments; fragment 2 dropped once and resent alone |
| P1 | `p1_two_databases` | PASS | both databases SQLCipher with HKDF keys; INIM tables share nothing with the engine's 221; clean restart keeps groups, peers, issued KeyPackages, messages, profiles; messaging continues |
| P2 | `p2_projection` | PASS | 9 payloads to 3 members: one row per MLS message id and per app event id (3 re-sent logical messages stored once); engine outbox empty (`MessageReceived` and `GroupJoined`) |
| P2 (invalidation) | `p2_invalidation` | PASS | Alice cut off from Bob and Dave, Carol reaches everyone: Carol delivers Dave's message on Bob's branch, Alice's branch becomes one commit deeper, Carol moves to it (epoch 3) and her row of Dave's message becomes `invalidated` (`MessageInvalidated` emitted); every commit reaches Carol after its parent (finding 1, case B) |
| C1 | `c1_restart_boundaries` | PASS | 7 boundaries; 5 messages each once; snapshots equal; fresh messages from all three once |
| C2 | `c2_sigkill_stress` | PASS | 15 SIGKILLs during the workload (steps 5…48; 4 while opening, 11 in the workload), file-backed network; 79 deliveries each exactly once; snapshots equal at epoch 8; fresh messages from all three; largest datagram 6 569 B |
| V1 | `v1_fault_campaign` | **blocked upstream** | renames by admins on both sides of the partition, with messages: most seeds split, and a seed that merges can lose a message at a member that switched branch (finding 1, case A) |
| V1b | `v1b_fault_campaign_one_side` | PASS | 20 seeds × 5 nodes, loss 10 %, dup 10 %, delay 0–2 s, 2\|3 partition 30–120 s, renames by one admin, invite, removal, messages: snapshots equal every time; 708 messages, 1 852 deliveries each exactly once; 8 296 datagrams, 2 164 lost, 1 825 retries (with B6; before: 706, 1 829, 8 860, 2 840, 2 317); no `FORKED` |
| V2 | `v2_concurrent_commits` | PASS | 5 seeds: all members on one branch (the lower committer's, as convergence.md orders); no committer applied its commit before its first DELIVERED |
| V3 | `v3_partition_fork_deeper_branch_merges` | PASS | 5 of 5 runs (20 of 20 with `INIM_P3_V3_RUNS=20`): every member on Bob's deeper branch, Carol's row of Alice's message `invalidated`; without the retry order (B6) 1 of 10 |
| X1 | `x1_bip340` | PASS | 19 vectors: 8 signatures reproduced with the given aux randomness, 19 verifications as expected (k256) |
| X2 | `x2_marmot_app_event` | PASS | kind-1210 example → `126e4707…1f52` (MDK and the canonical preimage); a profile.update app event crossed the engine unchanged |
| X3 | `x3_mdk_vectors` | PASS | `current-profile-required-set/v1` over the binding: outcomes as expected; required set `0x0006`, `0x0008`, `0x8003`, `0x8009` present; the other 33 vectors listed (27 legacy profile, 6 account devices) |
| X4 | `x4_no_relay_list` | PASS | no `0x8004` in INIM KeyPackages; an engine with Nostr routing cannot found a group requiring `0x8004` with an INIM member; no frame of any test carries a URL scheme |
| F1 | `f1_validation` | PASS | valid kept; tampered signature/content, wrong author, > 2 048 B, non-JSON, over-long fields refused; extra fields dropped; over MLS at Bob: 1 + 1 + 1 + 1 refused, 2 not newer |
| F2 | `f2_distribution` | PASS | sent after the 1:1 is established and on change, into groups; newest kept; survives restart |
| F3 | `f3_display` | PASS | petname wins; "Sam (unverified)" with two different fingerprints |
| F4 | `f4_import` | PASS | pasted kind 0 of the own npub kept with its signature; editing re-signs; another npub's refused |

## Findings

1. **A fork across a partition can stay split (MDK v0.23.0) — engine,
   report upstream.** Four members, partition {alice, carol} | {bob, dave};
   the two admins (alice, bob) each rename in the same epoch; each commit is
   confirmed by the member on its side and applied. After the heal a
   convergence pass runs on every member (the rival commit is
   `Buffered{epoch}`, then `GroupStateInvalidated` or a switch), but two
   engine behaviors keep the group split:
   - **A. Messages of the other branch are never witnesses, and are lost
     at a switch.** An app message sent on the other branch in the same
     epoch number is returned as `Ignored{InvalidEncoding}` (a redelivery
     is a `Duplicate`). A member counts witnesses only for the branch it is
     on: a side that posted keeps its branch, the other side keeps its own
     by the tie-break. Messages on both branches, or one message on the
     branch the tie-break does not pick → split; no messages, or messages
     only on the branch the tie-break picks → merged, but a member that
     moved to the winning branch never processes the winning branch's
     messages it ignored before the switch: they are lost at that member
     (`a_message_on_the_winning_branch_lost_at_the_switch`; a message of a
     later epoch is buffered and kept).
   - **B. A child commit that arrives before its parent is dropped.** If a
     rival branch is deeper and its second commit arrives first, the next
     pass drops it with no event; the parent, arriving later, is evaluated
     alone and loses. Parent first, then the child: the parent loses at
     first and the child brings its branch back (`GroupStateRevalidated`).
     After a partition INIM retries each frame on its own backoff (jitter
     from the frame id), so a later commit often arrives first: at node
     level the outcome then depends on the run.
   Marmot `protocol-core/convergence.md` counts a candidate branch's depth
   and witnesses inside the rollback horizon (`max_rewind_commits` = 5).
   Engine-level reproducer `crates/inim-mls/tests/upstream_partition_fork.rs`
   (E-0 harness, no INIM frames; deterministic; `--ignored`): the `a_*` and
   `b_*` tests fail today (5), the `control_*` ones pass (8). Through the node:
   `partition_fork_with_messages_stays_split` (`--ignored`). No MDK issue
   or commit after v0.23.0 covers it (checked 2026-12-14; related: MDK
   #4042, #3226/#3228, #2293; Amethyst #4121, PR #4073). Consequence: V1 as
   written stays blocked (D07). P2's invalidation clause is tested where
   every commit reaches the member after its parent (`p2_invalidation`).
   An earlier wording ("never merges; no convergence pass runs") was wrong
   and is withdrawn. **INIM mitigates B** (2026-12-15, ADR-021 item 5): to
   a silent peer retries keep send order, and when it is heard again every
   waiting frame is resent at once in send order (B6). V3 (deeper branch
   after a partition) merged in 1 of 10 runs without it and in 20 of 20
   with it. It cannot remove B where the network reorders datagrams of one
   burst (I2P may), and does not touch A. V1 stays blocked: with the
   mitigation a run on 2026-12-15 had seed 1001 split and seed 1002 merged
   but missing a message at one member (A, the switch); without it seeds
   1001–1004 and 1006 split, 1005 passed.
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

## Not done in Phase 3 (by design)
Enrollment, Cards, real I2CP (Phase 4); `SYNC_*` catch-up (Phase 8); a
forced `FORKED` for AC-T-17; queueing of user commits; reconciling an own
sent row lost in the crash window between freeze and row (ADR-007).

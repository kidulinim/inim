# E-0 — MDK engine over an INIM transport stand-in: test matrix

Criteria fixed **before the first run** (spec v0.12 §13 Phase 0, App. C E-0;
[p0-pins.md](p0-pins.md) §7). Lane L3, `crates/` only. Results:
[e0-results.md](e0-results.md). Decides the engine pin (ADR-001).

Code under test: `crates/inim-mls` (named `inim-mls-spike` in p0-pins §7; it
is the crate Phase 3 grows, so it carries the final name now) on
`cgka-engine` / `cgka-traits` / `storage-sqlite` at MDK tag `v0.23.0`.

## What E-0 is, and what it is not

E-0 runs the engine **as INIM would run it**, without I2P: the production
protocol profile (`Current`; the debug-only legacy profile is never used),
encrypted file-backed engine databases whose key comes from the profile root
key (`INIM/db/engine/v1`, spec §9.3), identities from Nostr secret keys with
the account identity proof signed by them, and an in-process bus standing in
for I2P datagrams. The bus delivers what the test tells it to, in the order
the test chooses, duplicates and drops included.

Not in E-0: I2P, frames, fragmentation, real latency (E-10 / Phase 3), the
final transport binding (ADR-021), INIM's own store (Phase 3).

## Host contract under test (H1–H4)

The engine leaves four duties to its host. E-0 states INIM's version and tests
it; if it holds, it goes into ADR-007 (option D) and ADR-021.

| | Duty | INIM rule tested |
|---|---|---|
| H1 | Freeze before the first send | Every engine output (commit, app message, Welcome) is recorded as an `OutboundFanout` in the **engine** database before its first transmission: one endpoint per recipient (E-0: member id; Phase 3: the member's I2P destination). A target is marked `Attempting` before each send. Invite Welcomes ride on the commit's fanout and are released only after confirmation. |
| H2 | Publish-before-apply | A commit is confirmed (`confirm_published_fanout`) on the **first recipient's transport ACK**; the remaining recipients are retried with the identical bytes until they ACK. |
| H3 | Receive | A frame is ACKed to its sender only after `ingest` returned. Delivered events are projected into INIM's store keyed by message id (idempotent) and only then deleted from the engine's pending-event outbox. |
| H4 | Restart | Open, `hydrate_all_stored_groups`, re-run every non-terminal fanout with its frozen bytes, re-project pending events, then advance convergence. |

Logical message identity: an app message is a Marmot app event whose id is a
hash of (author, `created_at`, kind, tags, content); INIM fixes `created_at`
when the user sends, so a re-send of the same logical message has the same
app event id. The projection key is that id.

## Rows

Test files: `crates/inim-mls/tests/e0_*.rs`. Run:
`cargo +1.97.1 test -p inim-mls -- --test-threads=1` (rows print their
measurements with `--nocapture`).

| Row | Test | Pass criterion |
|---|---|---|
| E0-1a | `e0_1a_pins` | `Cargo.lock`: every MDK package source is `git+https://github.com/marmot-protocol/mdk?tag=v0.23.0#64d29df981a28d20c9280ecf49edb779ec225d73`; `openmls` source is the git rev `d8f4c85cd43e8ee62723e4ba1d28ec618dd90562`; exactly one `libsqlite3-sys` (rusqlite git rev `0f1ab7393ae5d62d44a94a5a5107c00b23d4ed58`) and `sqlcipher-src` `420.0.0+sqlcipher-4.20.0…`; exactly one `nostr` package (git rev `4904ffb85f60178375a1dda659a61793f36f03b8`, the one MDK uses) |
| E0-1c | `e0_1c_fork_is_the_tag_plus_the_patch` | (added 2026-12-16, ADR-022) `Cargo.lock`: the six packages of the MDK repository (`cgka-engine`, `cgka-traits`, `fs-private`, `marmot-forensics`, `media-store`, `storage-sqlite`) come from `git+https://github.com/kidulinim/mdk?tag=v0.23.0-inim.2#64f6d470c588ad83dfdcf76b6756f1012d3520e8` and none from upstream; `crates/Cargo.toml` names upstream `v0.23.0` in the dependency lines and maps those six to the fork's tag in `[patch."https://github.com/marmot-protocol/mdk"]`; in the fork's checkout HEAD is that commit, `HEAD~2` is `64d29df981a28d20c9280ecf49edb779ec225d73` (v0.23.0), each of the two commits has one parent, and the `git diff` of each equals the diff of `docs/patches/mdk/0001-witness-completeness.patch` and `docs/patches/mdk/0002-own-sender-ratchet-after-rebuild.patch` respectively, byte for byte |
| E0-1b | `e0_1b_no_transport_crates` | No package in `Cargo.lock` named `transport-*`, `nostr-sdk`, `nostr-relay-pool`, `nostr-gossip`, `nostr-directory`, `nostr-relay-builder`, `marmot-session`, `marmot-app`, `marmot-observability`, `tungstenite`, `tokio-tungstenite`, `async-wsocket`, `reqwest`, `hyper`; `cargo tree -p inim-mls -e normal` contains no `tokio` (the engine needs no async runtime) |
| E0-2a | `e0_2a_one_to_one` | Alice founds a 1:1 group with Bob (`FoundingGroupCreated`); the Welcome goes raw over the bus (H1); Bob joins; 3 messages each way arrive once, with the right text and a `sender` equal to the author's x-only key (= npub); both at the same epoch with equal exporter secrets; both engine DB files are SQLCipher files (first 16 bytes are not `SQLite format 3\0`) and do not open with another root key |
| E0-2b | `e0_2b_group_invite_remove` | 3 members: Alice founds with Bob, invites Carol (commit fanout to Bob, Welcome released only after confirmation, H1–H2); each member's message reaches the other two; Alice removes Carol; after the removal Carol's engine reports her removal and does **not** deliver Alice's next message, which Bob receives |
| E0-2c | `e0_2c_identity_binding` | Each member's `Member.id` in every roster equals the x-only key of the Nostr secret that signed its account identity proof; a proof request for another account is refused by `NostrProofSigner` |
| E0-3 | `e0_3_concurrent_commits_converge` | Alice and Bob (both admins) each rename the group in the same epoch without seeing each other; both commits reach all three members, in different orders per member; after `advance_convergence` with a manual clock, all three hold the same epoch, the same name and equal exporter secrets, with no INIM code beyond delivery and advance; a message from each member is then read by the other two. The cutoff delays the engine asked for are printed |
| E0-4a | `e0_4a_restart_after_ingest_before_projection` | Bob ingests Alice's message and "crashes" (all handles dropped) before projecting it; after H4 the message is projected exactly once; the same frame delivered again yields no second event; a commit delivered again after restart does not change the epoch |
| E0-4b | `e0_4b_crash_after_send_before_freeze` | Alice's commit is created and the process stops before H1: after H4 the engine reports `PendingCommitRecovered`, the epoch is back, nothing was transmitted, a new commit succeeds and Bob converges on it |
| E0-4c | `e0_4c_crash_after_freeze_and_send_before_confirm` | Alice freezes and sends her commit to Bob, Bob applies it, Alice stops before confirming: after H4 the pending commit is **kept** (not rolled back), H2 re-sends the identical bytes (same transport id), Bob's duplicate is a no-op, Alice confirms; both at the same epoch with equal exporter secrets; messages both ways |
| E0-4d | `e0_4d_app_message_frozen_not_sent` | Alice's app message is frozen and the process stops before sending: after H4 the frozen bytes are sent and Bob projects the message once |
| E0-4e | `e0_4e_sigkill_stress` | A child process runs a scripted exchange between Alice and Bob (60 steps: messages both ways, a rename every 10 steps) under H1–H4 on encrypted files with a file bus, and is killed with `SIGKILL` at seeded random times, 15 times, then runs to completion. Invariants: every logical message projected exactly once on the receiver; none missing; no `GroupUnrecoverable`; final epochs and exporter secrets equal; a fresh message each way arrives |
| E0-5 | `e0_5_no_nostr_routing_or_urls` | For every group E0-2/E0-3/E0-6 create: no `0x8004` (Nostr routing), `0x8002` (Blossom image), `0x8006` (QUIC stream) or `0x8007` (avatar URL) component present; present components are printed; no `ws://`, `wss://`, `http://`, `https://` byte string in any KeyPackage, Welcome or commit the tests produce |
| E0-6 | `e0_6_welcome_sizes` | Founding groups of 2, 32 and 100 members: largest Welcome ciphertext, KeyPackage size, an invite-one-member commit size and wall time per size are printed and recorded in e0-results.md, against the 62 686-byte I2CP payload limit [M: F-9] |

**Changed after the first run (2026-12-16, owner decision, ADR-022).** The
engine is built from INIM's fork of `v0.23.0`. E0-1a's MDK clause ("every
MDK package source is `…marmot-protocol/mdk?tag=v0.23.0#64d29df9…`") no
longer holds and moves to the new row E0-1c, which checks the stronger
fact: the fork is exactly `v0.23.0` plus the reviewed patch. E0-1a's other
pins are unchanged and still tested. Later the same day, before any CI run
of E0-1c, the pin moved to `v0.23.0-inim.2` (ADR-022 P-2, results finding
12): E0-1c checks the fork's series of reviewed patches, one commit each,
as strictly as before.

## Decision rule (ADR-001)

All rows pass → ADR-001 is accepted on `v0.23.0` (commit `64d29df9`) and
H1–H4 become the basis of ADR-007 option D and ADR-021. A failing row names
what blocks: an engine defect (report upstream, keep the pin open), or an
INIM contract defect (fix the contract, rerun). No row is weakened after its
first run; a changed criterion is a new row.

## Marmot specification revision

MDK does not state which specification commit a tag implements. E-0 records
the spec snapshot by date: the last `marmot-protocol/marmot` commit before the
`v0.23.0` tag (2026-12-09 18:25 UTC) is `487afcd1a8e32a7a256a3f701fba23275f381f5f`
(2026-12-09 11:27 UTC). Recorded in `DEPENDENCIES.md` as the reading base,
not as a conformance claim.

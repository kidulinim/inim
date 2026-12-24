# ADR-007: Storage provider and key management

Status: **accepted** — option D (owner, 2026-12-13); host contract H1–H5 verified by E-0 (2026-12-14, locally and by the CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254)). Phase 2 key management implemented 2026-12-13.

## Context
OpenMLS/MDK storage is synchronous; atomic MLS+message transactions are required (spec 4, 9).

## Decisions (to confirm)
- `rusqlite` + `bundled-sqlcipher` (sqlx dropped). One DB, one transaction across MLS state + inbox/outbox + app tables.
- If `mdk-sqlite-storage` runs on SQLCipher, use it [TV]; otherwise implement `mdk-storage-traits` on our DB.
- DB key: random, wrapped by Android Keystore; optional passphrase (Argon2id) unlock; headless profiles: key file (0600) / inherited fd / OS keyring; env-var secrets discouraged.
- Tables (9.1): identity, contacts, peer_auth, key_ring, invitations, conversations, messages, mls_state, key_packages, outbox, inbox, group_event_log, revocations, settings, transit_policy, agent_permissions, approvals, audit_log, schema_migrations.
- Migrations transactional and tested on existing profiles.

## Phase 2 implementation (lane L3, 2026-12-13) — for the owner to confirm

Implemented in `crates/inim-core` ([design](../plans/p2-core-skeleton.md),
[criteria](../plans/p2-test-matrix.md)):

- rusqlite **0.37** / libsqlite3-sys 0.35 with `bundled-sqlcipher`
  (SQLCipher 4.6.1). This line is not a free choice: mdk-sqlite-storage 0.8.0
  uses it and `links = "sqlite3"` allows one libsqlite3-sys per build.
- DB key: 32 random bytes, raw SQLCipher key, wrapped by one protector per
  profile: `passphrase` (Argon2id 64 MiB / t=3 / p=1), `keyfile` (0600, owner
  check, no symlinks), `fd` (inherited descriptor), `platform`
  (`PlatformKeystore` trait: Android Keystore in Phase 7, OS keyring later).
  No env-var secrets. The wrap's associated data binds profile id, mode and
  KDF parameters.
- Verify on load: `cipher_integrity_check`, `quick_check`, migration
  checksums; WAL + `synchronous = FULL`; `secure_delete = ON`.
- Migrations: own runner on `schema_migrations` (§9.1), one transaction per
  migration, SHA-256 per migration, no downgrade.

## Findings for Phase 3 (pin test P5, [p0-pins.md](../plans/p0-pins.md) §0, §4)

The requirement (§4, §8.4): an MLS state transition and its message
processing result commit in **one** transaction, and a transition is never
applied twice. Why it matters: once OpenMLS has advanced the ratchet for a
message, the same ciphertext cannot be decrypted again. A crash between
"MLS state saved" and "message saved" loses that message for good, or,
the other way round, leaves a message without the state that produced it.

What `mdk-sqlite-storage` 0.8.0 does (read from its source):

- it runs on SQLCipher with the core's key parameters (P5): sharing one file
  works;
- its `Connection` is private (`with_connection` is `pub(crate)`, no
  constructor takes a connection): INIM cannot write in its transaction;
- it opens its own `BEGIN IMMEDIATE` for snapshots, rollback and group
  deletion, so even with access to the connection it could not run inside an
  outer transaction (SQLite: "cannot start a transaction within a
  transaction");
- OpenMLS writes during message processing are separate autocommit
  statements; MDK's atomicity is snapshot + rollback for commit races, not a
  transaction around one processed message. So MDK 0.8 on its own does not
  give §8.4 either (to be confirmed by a crash-injection test).
- names: MDK has `messages`, `groups`, `welcomes`, … in its schema.

The current MDK engine (Path 2) is built the other way: `storage-sqlite`
keeps OpenMLS and Marmot state on one connection on purpose, with a `cross/`
module for "code that must touch both sides in one transaction", and it keeps
the app timeline (messages) itself. It refuses caller-owned transactions.

## Options (to decide after ADR-001's engine choice)

| | Option | §8.4 one transaction | Effort | Risk / why not |
|---|---|---|---|---|
| A | INIM implements MDK's storage trait (OpenMLS `StorageProvider<1>` ≈ 50 methods + groups, messages, welcomes, snapshots) on its own connection; the core wraps each MDK call and its own rows in one transaction | yes | large | we re-implement crypto-state persistence that upstream tests; every MDK upgrade can change the traits |
| B | Patch `mdk-sqlite-storage` 0.8: take an external connection, turn its `BEGIN` into `SAVEPOINT` | yes | small code | **withdrawn**: the 0.8 line no longer exists upstream (repository replaced 2026-07-02), so this is a permanent fork of MDK, against §1 |
| C | Two databases (MDK's and INIM's), INIM replays after a crash | no | medium | on MDK 0.8 a crash between ratchet advance and message save is not recoverable by replay |
| D | **MDK is the store of record for MLS state and decrypted messages; INIM's database holds only transport and delivery state** (frames, outbox ciphertext, ACK levels, inbox ids, transport credentials), keyed by the Marmot event id; every INIM step idempotent; after a crash the core reconciles by event id against MDK | yes, if MDK's own storage commits MLS state and the message together | small–medium | holds only with an engine whose storage is atomic per processed message — proven by crash-injection tests, not assumed |
| E | One file, two connections | no | trivial | co-location only (one backup); no atomicity |

L3 recommendation:

- **Path 2 (current engine): D.** It matches how upstream storage is built,
  keeps INIM out of MLS persistence, and the §8.4 guarantee becomes a
  property of the engine that Phase 3 verifies with crash injection
  (CR fault tests). The INIM tables of §9.1 that duplicate engine state
  (`mls_state`, `messages`, `conversations`, `key_packages`) are not created;
  the spec's §9.1 list needs that note in v0.12.
- **Path 1 (stay on 0.8): A** is the only option that meets §8.4 without
  forking MDK; it is a large piece of work on a frozen dependency.

Earlier today this ADR recommended B. That was wrong: it missed that the
line is closed and that MDK's own `BEGIN IMMEDIATE` blocks nesting.

**Owner, 2026-12-13:** with the current engine, option D. Supporting facts
(p0-pins.md §6): the engine's own crash-kill suite over encrypted SQLite
(21 tests) and record-write atomicity tests (48) pass at `v0.23.0`; INIM's
own crash tests of option D are E-0 criterion 4.

## Decision (2026-12-14): option D and the host contract

Two SQLCipher databases per profile, keys derived from the profile root key
with HKDF-SHA256 (`INIM/db/core/v1`, `INIM/db/engine/v1`;
`inim_core::keystore::derive_db_key`). rusqlite **0.41** (the MDK tag's
line; one `libsqlite3-sys` per build). The engine database is the store of
record for MLS state, messages and **outbound fanouts**; the INIM database
holds identity, contacts, transport credentials and delivery bookkeeping,
keyed by Marmot ids, and never duplicates engine state.

The host contract (spec §6.7; code `crates/inim-mls/src/host.rs`; tests
E0-2…E0-4 in [e0-test-matrix.md](../plans/e0-test-matrix.md)):

| | Duty | How (engine API at `v0.23.0`) |
|---|---|---|
| H1 | Freeze before the first send | `OutboundFanout::stage` (one endpoint per recipient) + `put_outbound_fanout`; invites: `bind_sealed_welcomes(sealed, Some(&fanout))` in one transaction; target marked attempting (`mark_attempt_started_at`) and persisted before it is sent to. Recipients of a commit = the **committed** roster (`committed_roster`), not the projected one |
| H2 | Confirm on the first ACK | `mark_target_accepted`; pending commit → `confirm_published_fanout`; regenerated queued message → `set_queued_intent` at freeze, `retire_drained_queued_intent` once the message is resolved (an ACK, or every target refused for good; idempotent, as MDK's own session; at restart too — p3-results finding 11); owed Welcomes from `outstanding_sent_welcomes`, `mark_sent_welcome_delivered` on their ACK |
| H3 | Receive | `ingest` (group messages), `join_welcome` (Welcomes), ACK only after it returned; project `list_pending_application_events` into the INIM database idempotently by app event id, then `delete_pending_application_events` |
| H4 | Restart | open, `hydrate_all_stored_groups` (rolls back unfrozen commits: `PendingCommitRecovered`; keeps frozen ones), re-send every non-terminal fanout (frozen bytes), owed Welcomes, re-project pending events |
| H5 | Scheduler | per group: `advance_convergence`; freeze and send what it releases; publish `drain_auto_publish` / `drain_auto_proposals`; next wakeup = min(`prepare_convergence_cutoff_delay_ms`, poll while `has_queued_outbound_intents` or `has_pending_convergence_inputs`, `scheduled_self_remove_auto_commit_delay_ms`, now if `leave_redrive_owed`, within `QUEUE_POLL_MS` if the engine put the group back into its pending set during the call); schedule groups from `drain_pending_convergence_groups`, drained before **and after** each call (Phase 3 results finding 14, 2026-12-17) |

What E-0 showed (results: [e0-results.md](../plans/e0-results.md)): with
H1–H5, 15 SIGKILLs during a 60-step exchange (and 150 in exploratory runs)
lose and duplicate nothing; without H5 queued messages stay in the engine
forever; without the committed-roster rule a removed member never learns the
removal.

**SQLCipher memory security** is on in the engine (MDK's production default;
mlock and wipe of SQLite memory, process-wide, so it covers the INIM
database too). Engine database creation ≈ 1.6 s, reopen ≈ 60 ms; best effort
on Android (mlock budget). Kept.

## Phase 3 refinement (lane L3, 2026-12-14)
- The engine keeps transport records only for convergence and releases them
  (Marmot `retained-history.md`); it is not a chat history. INIM therefore
  keeps the delivered app payloads itself: migration 0002 adds `messages`
  (plus `peers`, `kp_issued`, `profiles`, `petnames`). This corrects spec
  §9.1 ("no INIM `messages` table").
- `messages.message_id` is the engine's id of the MLS message (SHA-256 of
  the MLS bytes, as in `MessageReceived`), `app_event_id` is unique per
  group so a re-sent logical message is stored once. The projection writes
  rows idempotently and only then deletes `MessageReceived` **and
  `GroupJoined`** from the engine's durable outbox (E-0 deleted only the
  former). `AppMessageInvalidated` marks a row `invalidated`; at open, rows
  whose engine record is `EpochInvalidated` are marked too.
- The engine's frozen fanout is the outbox; per-fragment progress is kept
  in memory and a restart resends every outstanding target whole.
- Own sent messages get an `out` row right after the freeze; a crash
  between the freeze and that row leaves the message sent without an own
  row (to be reconciled from the engine's sent record, Phase 5).
  *Closed 2026-12-24 (Phase 5 patch 1):* the `out` row is written **before**
  the engine gets the message (`messages.pending`, migration 0011), so an
  accepted message is never without its row, and at start a row the engine
  did not get is handed over, a fanout the node did not note is adopted
  (rows DL11, DL12). The order of what a device made for a group
  (`own_events`) and the state of each message at each recipient
  (`delivery`) are INIM's; they hold no ciphertext and no MLS state.
  *Phase 5 patch 2 (migration 0012):* so are the user's changes of groups
  (`changes`, `change_members`): the engine makes one at a time, and has no
  place for a second. A KeyPackage gathered for an invitation is kept there
  until the invitation is made; it is public material of somebody else's.
  The engine's queue is used only for what the engine queues by itself.

## Verification
E-0 rows E0-2…E0-4 (contract, crash at every boundary, SIGKILL stress);
Phase 3 repeats them over real frames. Blocking DB access on dedicated
threads; per-group mutation serialization.

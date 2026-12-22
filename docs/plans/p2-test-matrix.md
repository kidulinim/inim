# Phase 2 — test matrix (criteria fixed before the first CI run)

Register: AC-P2-D01 … AC-P2-D07. Design: [p2-core-skeleton.md](p2-core-skeleton.md).
Run of record: the `build-core` workflow on the commit in `main`; its
validator (`crates/ci/core-evidence.sh`, C1–C6) requires every row below to
appear as `... ok` in `test.log`.

## Rows → register

| Register | Rows |
|---|---|
| AC-P2-D01 `inimd` | D1, D2, D3, D6, D7, E4 |
| AC-P2-D02 `inim info` | C14, E1 (text and JSON), D4 (`unlock.mode` shown) |
| AC-P2-D03 identity import/export | C1–C3, C9, E1, E2, I1–I5 |
| AC-P2-D04 SQLCipher | S1–S4, C12, P5 |
| AC-P2-D05 Keystore abstraction | K1–K9, C6, C7, C8 |
| AC-P2-D06 migrations | G1–G8 |
| AC-P2-D07 lock/unlock | C4, C5, C10, D3, D4, D5, E3 |

## Core lifecycle — `crates/inim-core/tests/lifecycle.rs`

| Row | Test | Pass criterion |
|---|---|---|
| C1–C3 | `c1_c3_passphrase_profile_survives_restart` | init (passphrase) → unlocked, timeout 900; identity generated; after drop+reopen: Locked, `info` shows `identity: locked` and **does not contain the npub**, `own_identity` = `locked`; unlock → same npub; second unlock is idempotent (`changed: false`) |
| C4 | `c4_wrong_passphrase_throttled_and_audited` | 3 wrong → `bad_secret`; 4th attempt (right secret) → `rate_limited`; after the delay unlock succeeds with `failed_attempts_before = 3`, recorded in the `profile.unlock` audit row; no audit row contains the secret |
| C5 | `c5_wrong_method_refused` | passphrase profile + key-file unlock → `wrong_unlock_method` |
| C6 | `c6_keyfile_mode` | keyfile init → timeout 0; lock → unattended unlock from the header path; key file 0644 → `keyfile_insecure`; the same key material handed over directly unlocks |
| C7 | `c7_fd_mode` | fd init: header stores no path; header-path unlock → `wrong_unlock_method`; key material read from an fd unlocks; other material → `bad_secret` |
| C8 | `c8_platform_mode` | platform init with the software keystore; `info.unlock.platform_keystore` shown; Android transit default off; another platform key → refused, still Locked |
| C9 | `c9_export_confirmation_and_import_rules` | export without identity → `no_identity`; import returns the linkability warning; export without confirm → `confirmation_required`; with confirm → the imported nsec; generate after import → `identity_exists`; audit has export refused + ok and import ok |
| C10 | `c10_idle_lock` | timeout 1 s: not locked at once; locked (reason `idle`) 2 s later |
| C11 | `c11_init_rules_and_orphan_quarantine` | second initialize → `already_initialized`; a DB without a header is moved to `inim.db.orphan-*`, never opened or deleted |
| C12 | `c12_header_db_mismatch` | header of profile A over DB of profile B → `storage_integrity`, not opened |
| C13 | `c13_profile_dir_permissions` | profile dir 0755 → refused |
| C14 | `c14_info_sections` | uninitialized `info`: state, `transport.status = not_configured`, transit defaults (headless: on, 50 %), `groups.count = null`, `identity.status = none` |

## Daemon process — `crates/inimd/tests/daemon.rs`

| Row | Test | Pass criterion |
|---|---|---|
| D1 | `d1_access_control` | socket/token/lock 0600, dir 0700; `info` before `hello` → `unauthorized` and connection closed; `hello` with a wrong token → same; after a valid hello: unknown method → `method_not_found`, unknown param → `invalid_params`; `describe` lists ≥ 10 methods, API 1 |
| D2 | `d2_single_owner` | second `inimd` on the same profile exits 3 with "owned by another inimd"; the first keeps serving |
| D3 | `d3_lifecycle_and_restart` | unlock before init → `not_initialized`; init twice → `already_initialized`; locked → `locked`; wrong passphrase → `bad_secret`; stop removes socket and token; restart → Locked; unlock → same npub; the passphrase is not in the daemon log |
| D4 | `d4_keyfile_unattended` | keyfile profile restarts already unlocked; `info.unlock` = keyfile, unattended |
| D5 | `d5_fd_mode` | fd profile restarts Locked without the fd; with `--unlock-fd 3` (key file on fd 3) it starts unlocked |
| D6 | `d6_sigterm` | SIGTERM → exit 0, socket and token removed, "profile locked" in the log |
| D7 | `d7_line_limit` | a line over 1 MiB → `invalid_request`, connection closed |

## CLI end to end — `crates/inim-cli/tests/cli.rs`

| Row | Test | Pass criterion |
|---|---|---|
| E1 | `e1_user_path` | `daemon start` → uninitialized; `init --passphrase-stdin`; `identity generate`; `info` JSON has the npub, mode, SQLCipher 4.x; text `info` shows npub and `unlock     passphrase`; wrong unlock exit 1 `bad_secret`; export without confirm exit 4, with `--confirm` prints `nsec1…`; `daemon stop`; `info` exit 3; restart → locked → unlock → same npub; daemon log holds neither passphrase nor nsec |
| E2 | `e2_import` | `identity import --stdin` succeeds and prints the warning; `identity generate` then → exit 1, `identity_exists` in JSON |
| E3 | `e3_agent_keyfile_profile` | `init --unlock keyfile` with no prompt; restart → unlocked, timeout 0; `lock` then `unlock` (no secret) re-reads the key file |
| E4 | `e4_stop_frees_the_profile` | added 2026-12-22: `daemon stop` returns only once the profile is free: an owner that answers `shutdown`, removes its socket and holds the owner lock for a second more keeps the command waiting that second |

**Row E4 (2026-12-22, after CI run 51050435965).** That run was red on E1,
for the first time in 28 runs: `daemon start` failed right after `daemon
stop`. The row is right; the command was not. `inim daemon stop` returned
when `inimd`'s socket was gone, and `inimd` lets go of the profile (the
`flock` on `inimd.lock`) a moment later; an `inimd` started in between exits
with status 3, "profile is owned by another inimd". Measured locally, the
moment is 0.4 ms (median of 40 stops, 4.6 ms at most), up to 36 ms with the
disk and both cores busy. With the removal of the token file made 100 ms
slower 2 of 20 restarts failed, with 300 ms 20 of 20, always with that
message, and E1 failed at the same line as in CI (E3's restart too). The
runner of that run was 2.2 times slower than the one before it (all tests
4 631 s against 2 067 s) and 4.9 times where the tests mostly write to disk.
`daemon stop` now waits until the owner lock is free. With the same delays,
and with 1 s, E1 … E4 pass; with the old condition E4 fails every time.

Also, tests only: a command in `cli.rs` that must succeed and does not now
shows its status and output (that run's log had only the line number), and
`daemon.rs` waits until `inimd` can be connected to, not until its socket
file is there.

## Unit rows (named in the validator)

| Row | Test | Pass criterion |
|---|---|---|
| K1 | `keystore::tests::passphrase_wrap_round_trip_and_wrong_secret` | wrap/unwrap; other passphrase → `bad_secret` |
| K2 | `keystore::tests::header_edits_fail_closed` | other profile id, KDF parameter, ciphertext bit, mode → `bad_secret` |
| K3 | `keystore::tests::protector_cbor_round_trip_and_shape` | CBOR round trip; fields that do not match the mode refused |
| K4 | `keystore::tests::kdf_ceiling_enforced` | m over the ceiling refused at derive and parse; test parameters below the floor |
| K5 | `keystore::tests::kek_text_format` | strict `INIM-KEK-V1:` + 64 lowercase hex |
| K6 | `keystore::tests::kek_file_permissions` | created 0600, never overwrites, 0640 refused, symlink refused |
| K7 | `keystore::tests::platform_protector` | other platform key or alias refused |
| K8 | `keystore::tests::kek_file_permissions` (root part) | key file owned by another uid refused — **runs only as root**; unprivileged runs print `K8 SKIPPED` (validator C6 checks the line is there exactly when uid ≠ 0) |
| K9 | `keystore::tests::hkdf_db_keys` | added 2026-12-14 with the two-database split (ADR-007 D, spec §9.3): HKDF-SHA256 matches RFC 5869 test case 3; the `INIM/db/core/v1` and `INIM/db/engine/v1` keys differ from each other and from the root key |
| S1 | `storage::tests::create_reopen_wrong_key` | new file encrypted, 0600; reopen reads data; wrong key → `bad_secret`; create over existing → `already_initialized` |
| S2 | `storage::tests::plaintext_database_refused` | plain SQLite file → `storage_integrity` |
| S3 | `storage::tests::corrupted_page_detected` | one flipped byte in the last page → `storage_integrity` from `cipher_integrity_check` |
| S4 | `storage::tests::upgrade_on_open` | v1 file opened by a v2 build → migration 2 applied; v1 build then refuses (`schema_too_new`) |
| G1 | `storage::migrations::tests::shipped_list_is_contiguous` | shipped list 1..n |
| G2 | `storage::migrations::tests::fresh_database_reaches_latest` | 0 → latest; second run applies nothing |
| G3 | `storage::migrations::tests::upgrade_existing_profile_keeps_data` | v1 profile with data → v2, rows kept |
| G4 | `storage::migrations::tests::failing_migration_rolls_back` | failing v2 leaves v1 and no partial DDL |
| G5 | `storage::migrations::tests::newer_database_refused` | `schema_too_new` |
| G6 | `storage::migrations::tests::edited_migration_refused` | changed migration text → `storage_integrity` |
| G7 | `storage::migrations::tests::user_version_mismatch_refused` | `user_version` ≠ history → `storage_integrity` |
| G8 | `storage::migrations::tests::gapped_list_refused` | list with a gap refused |
| I1 | `identity::tests::nip19_vector_round_trip` | NIP-19 test vector nsec ↔ hex; import → export returns the same nsec |
| I2 | `identity::tests::npub_never_changes` | second generate/import → `identity_exists` |
| I3 | `identity::tests::strict_parser` | hex, npub, malformed refused |
| I4 | `identity::tests::export_without_identity` | `no_identity` |
| I5 | `identity::tests::tampered_public_key_detected` | stored pubkey ≠ secret key → `storage_integrity` |
| B1 | `tests::vectors_round_trip` (inim-cbor) | RFC 8949 vectors + inimctl vectors byte-exact |
| B2 | `tests::refusals` (inim-cbor) | the 31 refusal inputs of `inimctl.py --selftest` / fork K1–K9, same reasons |

## Mutation check (local, 2026-12-13)

Each mutation applied alone, the named tests run, source restored.

| # | Mutation | Result |
|---|---|---|
| M1 | KDF parameters removed from the wrap's associated data | killed (K2) |
| M2 | `cipher_integrity_check` / `quick_check` skipped on open | killed (S3) |
| M3 | any `hello` token accepted | killed (D1) |
| M4 | identity-exists check removed | killed (I2) |
| M5 | migration SQL run outside its transaction | killed (G4) |
| M6 | unlock throttle disabled | killed (C4) |
| M7 | export confirmation ignored | killed (C9) |
| M8 | key-file mode check removed | killed (C6) |
| M9 | `schema_too_new` check disabled | killed (G5) |
| M10 | `quick_check` result ignored | **survives**: every on-disk corruption the tests can make is caught first by the page HMAC (`cipher_integrity_check`); `quick_check` stays as defense in depth for logically corrupt but authentic pages. Follow-up test idea: corrupt a B-tree through `PRAGMA writable_schema` |
| M11 | key-file owner check removed | killed only as root (K8); survives unprivileged — same class as F-8 S3a |

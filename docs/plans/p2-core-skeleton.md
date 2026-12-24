# Phase 2 — core skeleton (lane L3): design

Register: AC-P2-D01 … AC-P2-D07. Spec §3, §4, §5.1, §9, §10.2, §11, §13
Phase 2. Criteria: [p2-test-matrix.md](p2-test-matrix.md). Pins:
[p0-pins.md](p0-pins.md). Code: `crates/` only (nothing under `i2pd-fork/`).

## 1. Workspace

| Crate | Kind | Content |
|---|---|---|
| `inim-cbor` | lib | ADR-003 deterministic CBOR (strict decoder, same vectors as `inimctl.py --selftest` / fork `test-cbor`) |
| `inim-core` | lib, sync | profile directory and header, key protection ("Keystore abstraction"), SQLCipher storage, migrations, identity, audit log, lock/unlock state machine, `info` |
| `inim-ipc` | lib | JSON-RPC 2.0 over JSON-Lines: wire types, method table, error codes, owner token, blocking client |
| `inimd` | bin | owner daemon: profile lock, unattended unlock, Unix socket, dispatch on blocking threads, idle lock, signals |
| `inim-cli` | bin `inim` | thin client: `daemon start/stop/status`, `init`, `unlock`, `lock`, `info`, `identity show/generate/import/export`, `audit`, `describe`, `--format json` |
| `inim-mls` | lib + tests | (since 2026-12-14, replaces the Path 1 pin crate `inim-mdk-pin`) Marmot layer on MDK `v0.23.0`; E-0 ([e0-test-matrix.md](e0-test-matrix.md)) |

`inim-core` has no async runtime: the same code runs in `inimd` and, through
UniFFI, in the Android app (Phase 7). The daemon serializes every call on one
mutex and runs it with `spawn_blocking` (§4: OpenMLS/MDK storage is
synchronous; §9.4: the owner serializes all mutations).

## 2. Profile directory

```text
<profile>/            0700, owned by the user (refused otherwise)
  profile.cbor        header (CBOR, ADR-003): id, created_at, lock_timeout_s, unlock protector
  inim.db             SQLCipher 4 (+ -wal/-shm while open), 0600
  inimd.lock          flock of the owner + its pid
  inimd.sock          IPC socket, 0600, same-uid peers only
  ipc.token           owner token, 0600, new at every daemon start
  inimd.log           daemon log when started by `inim daemon start`
```

Default: `$XDG_DATA_HOME/inim/profiles/default`, else
`~/.local/share/inim/profiles/default`; `--profile` / `INIM_PROFILE`.

## 3. Key protection (AC-P2-D05, §9.3)

The DB key is 32 random bytes, never stored in clear. One protector wraps it
(XChaCha20-Poly1305; associated data = CBOR of domain `INIM/dbkey-wrap/v1`,
profile id, mode, KDF parameters, so an edited header fails closed):

| Mode | KEK | Unlock | Default auto-lock |
|---|---|---|---|
| `passphrase` | Argon2id v1.3, 64 MiB, t=3, p=1, 16-byte salt | `inim unlock` | 900 s |
| `keyfile` | 32 random bytes, file `INIM-KEK-V1:<hex>`, 0600, owner = user, no symlink | automatic at daemon start; `inim unlock` re-reads | never |
| `fd` | same content from an inherited fd (`inimd --unlock-fd N`) | at start; `inim unlock --key-file` | never |
| `platform` | the platform keystore wraps the DB key (`PlatformKeystore` trait) | the app | never (the app sets it at init) |

- `platform` is the seam for Android Keystore (Phase 7 via UniFFI) and OS
  keyrings; Phase 2 ships the trait and a software stand-in for tests only.
  Biometrics only authorize the platform key (§9.3).
- No environment-variable secrets (§9.3 discourages them).
- KDF parameters are checked against a ceiling before each derivation (a
  header cannot make the daemon allocate gigabytes) and a floor at creation.
- SQLCipher gets the raw key (`x'…'`), `cipher_compatibility = 4`,
  `temp_store = MEMORY` — the same parameters as mdk-sqlite-storage 0.8.0, so
  both can open one file (pin test P5).
- Failed unlocks: 3 free, then 1, 2, 4 … 60 s delay; the count is written to
  the audit log at the next successful unlock (the DB is closed while locked).

## 4. Storage and migrations (AC-P2-D04, D06)

- Open: key, SQLCipher presence check, key check, `foreign_keys`,
  `secure_delete`, WAL + `synchronous = FULL`, then **verify on load** (§9.2):
  `cipher_integrity_check` (page HMACs), `quick_check`, migration history.
  A plain-SQLite file, a wrong key or a corrupt page stops the open.
- Migrations: numbered 1…n, each in one IMMEDIATE transaction with its
  `schema_migrations` row and `PRAGMA user_version`; SHA-256 of each applied
  migration stored and compared; a newer database is refused
  (`schema_too_new`), never downgraded.
- Migration 1: `identity`, `settings`, `audit_log` (+ `schema_migrations`).
  Other §9.1 tables come with the phase that defines them. Names avoid MDK's
  (`messages`, `groups`, `welcomes`, `openmls_*` …) — see ADR-007.

## 5. Identity (AC-P2-D03, §5.1)

- `generate_identity`, `import_identity` (strict `nsec1…`), once per profile:
  the npub never changes (`identity_exists` afterwards).
- Import returns the linkability warning (§5.1); the CLI prints it before the
  prompt.
- `export_identity` needs `confirm = true` (CLI: `--confirm` or typing
  `EXPORT`); refused and successful exports are audited.
- Stored key checked against the stored public key at every unlock.
- MLS signing keys are Phase 3 (MDK), separate from the Nostr key (§5.2).

## 6. Owner daemon and IPC (AC-P2-D01, D02, D07)

- One owner: `flock` on `inimd.lock`; a second `inimd` exits with status 3.
  The kernel drops the lock on crash, so there is no stale lock; socket and
  token are replaced only while holding it.
- Access: 0700 directory, 0600 socket, `SO_PEERCRED` uid = daemon uid
  (otherwise closed without a byte), first request `hello` with the owner
  token (constant-time compare; a bad hello closes the connection). Since
  Phase 6 patch P6.1 also with the token of an agent, a second socket for
  agents, 10 s for the `hello`, and the daemon's memory closed to other
  programs of its user ([ADR-015](../adr/ADR-015-agent-api.md)).
- JSON-RPC 2.0, one object per line, ≤ 1 MiB; strict parameters
  (`deny_unknown_fields`); secret parameters parsed straight into
  zeroize-on-drop structs; requests are logged by method name and outcome
  code only.
- Methods (Phase 2): `hello`, `describe`, `info`, `initialize`, `unlock`,
  `lock`, `generate_identity`, `import_identity`, `export_identity`,
  `get_own_profile`, `list_audit_log`, `shutdown`. Typed outcomes
  (`state`, `changed`, `migrations_applied`, …), stable error codes in
  `error.data.code` (`locked`, `bad_secret`, `rate_limited`, …).
- Stop: `shutdown`, SIGTERM or SIGINT → lock the profile, remove socket and
  token, exit 0. The owner lock goes last: `inim daemon stop` waits for it
  (`ProfilePaths::is_owned`), so a `daemon start` right after it finds the
  profile free (row E4).

`inim info` sections: app, profile, state, unlock (mode, unattended, timeout,
KDF), identity (`locked` while locked — the npub is inside the DB), storage
(SQLCipher version, schema version), transport (`not_configured`, Phase 4),
transit (platform defaults of §7.7, `applied: false`), groups (`null`, Phase 3).

## 7. Points for the owner / main reviewer

1. **ADR-001 (root decision)**: `mdk-core` 0.8 is a closed line; choose
   Path 1 (stay: OpenMLS 0.8.3, MIP `0a827b7`, two DoS advisories stay open)
   or Path 2 (evaluate the current MDK engine before Phase 3)
   ([p0-pins.md](p0-pins.md) §0). Phase 2 code works with both; only the
   `rusqlite` line follows the engine.
2. **ADR-007**: options A–E; recommendation depends on the path (D for
   Path 2, A for Path 1).
3. **ADR-020** (proposed): relay list — a placeholder on Path 1, "never
   carry `0x8004`" on Path 2.
4. **ADR-003**: the profile header is the second INIM-own CBOR structure
   (after the F-8 control channel); it uses the proposed profile unchanged.
   ADR-003 asks the owner to confirm the profile.

## 8. Not in Phase 2 (by design)

OS-keyring and Android Keystore implementations of `PlatformKeystore`
(Phase 7 / when a desktop UI needs it); agent tokens and capabilities
(Phase 6); backup/export of the profile (Phase 11, §9.5); the profile's
LeaseSet encryption keys (§9.3 last item, Phase 4 with the Destination);
changing the unlock mode or passphrase of an existing profile (needs its own
re-wrap command; small, not required by §13 Phase 2).

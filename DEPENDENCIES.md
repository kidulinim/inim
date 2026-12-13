# DEPENDENCIES.md

Exact pins and provenance for everything INIM depends on (specification §4, §16).
Upgrades require the compatibility tests in §15 before adoption.

Status legend: **PINNED** — frozen for Phase 0/1 · **CANDIDATE** — needs the ADR-001
pinning check (build + tests) before it becomes PINNED · **[TV]** — to verify
(specification §0.1) before relying on it.

## Toolchain

| Item | Pin | Status |
|---|---|---|
| Rust edition | 2024 | PINNED (specification §4) |
| Rust MSRV | ≥ 1.90 (mdk-core 0.8 requirement **[V]**) | PINNED (specification §4); `rust-version = "1.90"` in `crates/Cargo.toml`, CI job `msrv` |

## Marmot / MLS engine

Pinning check: `crates/inim-mdk-pin` (ADR-001), review in
[docs/plans/p0-pins.md](docs/plans/p0-pins.md). Versions below are enforced by
`crates/Cargo.lock` and test P1.

| Crate / artifact | Pin | Provenance | Status |
|---|---|---|---|
| `mdk-core` | **=0.8.0** | crates.io; published from marmot-protocol/mdk `575ae29d` (`.cargo_vcs_info.json`); **last release of a closed line**: upstream replaced the `mdk-*` crates by a new engine on 2026-07-02 (`9db9dbc0`; current: git tag `v0.23.0`, not on crates.io) | Path 1 of ADR-001, checked by the pin test — owner chooses the path ([p0-pins.md](docs/plans/p0-pins.md) §0) |
| `mdk-storage-traits`, `mdk-memory-storage`, `mdk-sqlite-storage` | **=0.8.0** | crates.io; published from mdk `729fec96` | PINNED by the pin test — owner confirmation pending |
| `openmls` | **=0.8.3** | crates.io (2026-10-22), newest of the 0.8 line, inside mdk-core 0.8.0's range `^0.8.1` (0.9 is outside it). Fixes over 0.8.1: GHSA-gc79-23g3-8g52 (High), GHSA-94v4-rg25-x625, GHSA-p276-g3f3-wwgh. **Still open on the 0.8 line**: GHSA-rrmv-c79f-cf5r, GHSA-w62v-gv48-63rh (fixed only in 0.9.0, not backported) | Path 1 — proposed amendment to ADR-001, owner decision |
| `openmls_traits` / `openmls_rust_crypto` / `openmls_basic_credential` | 0.5.0 / 0.5.1 / 0.5.0 | crates.io; same as mdk-core 0.8.0's lockfile | PINNED by the pin test |
| `nostr` | 0.44.8 | crates.io; mdk-core requires `^0.44` (its lockfile: 0.44.2) | Cargo.lock |
| Marmot protocol (MIP-00..03) | **commit `0a827b750b5f20df56dadc2ea8a15cf3aa372704`** (2026-03-31, "Fix MIP-03 minimum encrypted content length") | github.com/marmot-protocol/marmot | CANDIDATE — replaces `f825024f`, which is the post-MIP "v2 spec" (MIP files removed 2026-07-02, `c47436a6`). Delta: MIP-01 extension v3 (`387fe67`, disappearing messages) is not implemented by MDK 0.8.0. Owner confirms (AC-P0-02) |
| MLS ciphersuite | `MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519` (only required Marmot suite **[V]**; KeyPackage tag `0x0001` checked by P2) | RFC 9420 / MDK default | PINNED (specification §4) |
| Relay list in Marmot objects | `wss://inim.invalid` (RFC 6761) | MDK 0.8.0 refuses empty relay lists (P4) | PROPOSED — ADR-020 |

**Do not copy code from `whitenoise-rs`** (AGPL-3.0 licensed — and this repository is
AGPL-3.0 as well; MDK/OpenMLS are MIT **[V]**). MDK code is used as a dependency only.

## I2P router

| Item | Pin | Provenance | Status |
|---|---|---|---|
| i2pd base for the INIM fork | **2.61.0** (owner decision 2026-11-14) | github.com/PurpleI2P/i2pd (BSD-3-Clause) | PINNED — I2CP option names and Datagram2/3 presence verified against the 2.61.0 sources (docs/verification/i2pd-2.61.0-phase0.md); runtime behavior confirmed only by Phase 1 experiments |
| i2pd fork requirements | F-1…F-11 (specification Appendix A) | in this repository (`i2pd-fork/`) | F-1, F-11 implemented (patches 0001–0002), verified by E-1 |

## Storage / serialization

| Item | Pin | Status |
|---|---|---|
| `rusqlite` + `bundled-sqlcipher` | **rusqlite 0.37.0 / libsqlite3-sys 0.35.0**, SQLCipher **4.6.1 community** (bundled), crypto: system libcrypto (feature `vendored-openssl` builds OpenSSL for Android) | PINNED by Cargo.lock; the line is forced by mdk-sqlite-storage 0.8.0 (`links = "sqlite3"`, one libsqlite3-sys per build) — ADR-007 |
| SQLCipher parameters | raw 32-byte key (`x'…'`), `cipher_compatibility = 4`, `temp_store = MEMORY`, WAL, `synchronous = FULL`, `secure_delete = ON` | same key parameters as mdk-sqlite-storage 0.8.0 (pin test P5) |
| `mdk-sqlite-storage` on SQLCipher | runs on SQLCipher **[V: P5]**; keeps its connection private → no shared transaction with INIM tables | ADR-007 decides before Phase 3 |
| Passphrase KDF | Argon2id v1.3, 64 MiB, t = 3, p = 1, 16-byte salt (crate `argon2` 0.5.3) | ADR-007 (draft) |
| DB-key wrap | XChaCha20-Poly1305 (`chacha20poly1305` 0.10.1), AD = CBOR `INIM/dbkey-wrap/v1` | ADR-007 (draft) |
| CBOR | deterministic encoding for INIM-own wire structures; Rust implementation `crates/inim-cbor` (vectors shared with `inimctl.py --selftest`) | PINNED (specification §4, ADR-003 freezes the profile) |

## Protocol profile

| Item | Value |
|---|---|
| Marmot event kinds (MDK) | KeyPackage 30443 (legacy 443 accepted on read), Welcome rumor 444 in gift wrap 1059, group events 445 |
| Group data extension | type `0xF2EE` |
| Compatibility | content-compatible with Marmot; **not** wire-compatible with WhiteNoise clients |

## Rust crates (supporting)

Workspace `crates/` (Phase 2). Exact versions are in `crates/Cargo.lock`
(committed); the direct dependencies as resolved on 2026-12-13:

| Crate | Version | Use |
|---|---|---|
| `tokio` | 1.54.2 | daemon runtime (inimd only; inim-core is synchronous) |
| `clap` | 4.6.10 | CLI / daemon arguments |
| `serde` / `serde_json` | 1.0.230 / 1.0.157 | JSON-RPC (local IPC) |
| `argon2` | 0.5.3 | passphrase KDF |
| `chacha20poly1305` | 0.10.1 | DB-key wrap |
| `sha2` | 0.10.9 | migration checksums |
| `getrandom` | 0.3.4 | key, salt, nonce, token generation |
| `zeroize` / `subtle` | 1.9.2 / 2.6.1 | secret wiping, constant-time compares |
| `rustix` | 1.1.6 | euid, umask, `O_NOFOLLOW`, signals in tests |
| `rpassword` | 7.5.5 | hidden terminal prompts |
| `tracing` / `tracing-subscriber` | 0.1.44 / 0.3.23 | logs (never secrets) |
| `thiserror` | 2.0.21 | error types |
| `hex` | 0.4.3 | encodings |
| `tempfile` | 3.27.0 | tests only |

Every version that ships goes into this file. MSRV 1.90 is checked by the
`build-core` workflow (job `msrv`, `cargo +1.90.0 build --locked`).

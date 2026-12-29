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
| Rust toolchain | **1.97.1** — the MDK tag's (`rust-toolchain.toml` at `v0.23.0`); `crates/rust-toolchain.toml` | PINNED with the MDK tag (ADR-001) |
| Rust MSRV of the engine-free crates | 1.90 (`inim-cbor`, `inim-wire`, `inim-core`, `inim-ipc`, `inim-i2cp`, `inim-els`, `inim-transport-api`, `inim-transport`, `inim-stream`, `inim-cli`, `inim-mcp`); `inim-mls`, `inim-node`, `inimd` (hosts the node since Phase 4 WP5b) 1.97 | CI job `msrv` |

## Marmot / MLS engine (ADR-001, accepted)

Verified by E-0 ([e0-results.md](docs/plans/e0-results.md)); E0-1a and E0-1c
check the sources below in `crates/Cargo.lock`.

| Crate / artifact | Pin | Provenance | Status |
|---|---|---|---|
| `cgka-engine`, `cgka-traits`, `storage-sqlite` (+ `marmot-forensics`, `media-store`, `fs-private`) | **MDK tag `v0.23.0`**, commit `64d29df981a28d20c9280ecf49edb779ec225d73` (2026-12-09), built from **INIM's fork tag `v0.23.0-inim.2`**, commit `64f6d470c588ad83dfdcf76b6756f1012d3520e8` = v0.23.0 + [0001-witness-completeness.patch](docs/patches/mdk/0001-witness-completeness.patch) + [0002-own-sender-ratchet-after-rebuild.patch](docs/patches/mdk/0002-own-sender-ratchet-after-rebuild.patch) | github.com/marmot-protocol/mdk, MIT; not on crates.io (`publish = false`). Fork: github.com/kidulinim/mdk (plain public repository, MIT kept; `[patch]` in `crates/Cargo.toml`; ADR-022; E0-1c checks it is v0.23.0 plus exactly those patches, one commit each). A patch is removed when MDK ships the same rule and V1 passes on its release | PINNED |
| `openmls` (+ `openmls_traits`, crypto providers) | git `d8f4c85cd43e8ee62723e4ba1d28ec618dd90562` (0.10.0-rc.1) | the commit the MDK tag pins; never moved on its own. Its RFC 9420 interop vectors (mlswg/mls-implementations) run in CI with that revision's own vector tests (`crates/ci/mls-vectors.sh`, row X6, AC-T-22) | PINNED |
| `libsqlite3-sys` (SQLCipher) | git rusqlite `0f1ab7393ae5d62d44a94a5a5107c00b23d4ed58` → `sqlcipher-src` 420.0.0 = **SQLCipher 4.20.0**, SQLite 3.54.1 | MDK's `[patch.crates-io]` (RUSTSEC-2026-0502), mirrored in `crates/Cargo.toml` | PINNED |
| `hax-lib-macros` | git cryspen/hax `8f9cb576e58f6cc7e9ed249a7d4439b0f7ed0da7` | MDK's `[patch.crates-io]`, mirrored | PINNED |
| `nostr` | git nostrdevkit/nostr `4904ffb85f60178375a1dda659a61793f36f03b8` (0.45.7) | the MDK tag's revision; the core uses the same one (one `nostr` per build). Protocol library only. Since patch D10 `inim-wire` uses its NIP-44 v2 (feature `nip44`) to seal a request to an npub (ADR-024); checked against the NIP's vectors and an independent implementation (`crates/ci/box-vectors.py`) | PINNED |
| Marmot specification | **v2**, read at `487afcd1a8e32a7a256a3f701fba23275f381f5f` (last commit before the MDK tag) | github.com/marmot-protocol/marmot; MDK names no spec commit per tag — a reading base, diffed on every tag move | PINNED (reading base) |
| MLS ciphersuite | `MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519` (`0x0001`) | Marmot required suite | PINNED |
| Group app components INIM creates | `0x0001` component list, `0x8001` group profile, `0x8003` admin policy, `0x800c` lifecycle (the engine's defaults) | E0-5 | never `0x8004` Nostr routing (ADR-020); INIM's own components take ids ≥ `0xF000` |
| Engine crates never linked | `transport-*`, `marmot-session`, `marmot-app`, `marmot-observability`, `nostr-directory`, any relay/pool/SDK crate | E0-1b | — |

Engine behaviour INIM relies on (host contract H1–H5, ADR-007): convergence
cutoff 1 000 ms; background work bounded to 500 ms per call; queued sends
behind a pending convergence; SQLCipher memory security on (process-wide).
`ed25519-dalek` 3.0.0 (the version OpenMLS's RustCrypto provider already
locks) is test-only in `inim-node`, where row X7 (AC-T-22) checks the MLS
signatures of INIM's KeyPackages itself; since Phase 4 WP1 it ships in
`inim-i2cp` (below).
Superseded: `mdk-core` 0.8.0 / `openmls` 0.8.3 / MIP `0a827b7` (Path 1,
closed — [p0-pins.md](docs/plans/p0-pins.md)).

**Do not copy code from `whitenoise-rs`** (AGPL-3.0 licensed — and this repository is
AGPL-3.0 as well; MDK/OpenMLS are MIT **[V]**). MDK code is used as a dependency only;
INIM's one change to it lives in its fork (ADR-022), not in this repository.

## I2P router

| Item | Pin | Provenance | Status |
|---|---|---|---|
| i2pd base for the INIM fork | **i2pd-hardened 3.0.0.1-hardened3**, `1c416e1e5cb857eedc9f899d42deb95b06148fe9` (since 2026-12-29; the project's own build by owner decision 2026-12-24; before: 2.61.0, owner decision 2026-11-14) | github.com/kidulinim/i2pd-hardened = github.com/PurpleI2P/i2pd 3.0.0.1 with later corrections (BSD-3-Clause) | PINNED — I2CP option names and Datagram2/3 presence verified against its sources (docs/verification/i2pd-3.0.0.1-base.md); why and what changed: docs/plans/i2pd-base-3.0.0.1.md |
| i2pd fork requirements | F-1…F-11 (specification Appendix A) | in this repository (`i2pd-fork/`) | F-1, F-11 implemented (patches 0001–0002), verified by E-1 |

## Storage / serialization

| Item | Pin | Status |
|---|---|---|
| `rusqlite` + SQLCipher | **rusqlite 0.41.1**, feature `bundled-sqlcipher-vendored-openssl`; `libsqlite3-sys` from the MDK patch (SQLCipher 4.20.0) | PINNED by Cargo.lock; the line follows the MDK tag (`links = "sqlite3"`: one per build) — ADR-007 |
| SQLCipher parameters (INIM database) | raw 32-byte key (`x'…'`), `cipher_compatibility = 4`, `temp_store = MEMORY`, WAL, `synchronous = FULL`, `secure_delete = ON` | ADR-007 |
| Database keys | HKDF-SHA256 from the profile root key: `INIM/db/core/v1`, `INIM/db/engine/v1` (`hkdf` 0.12.4) | ADR-007, spec §9.3 |
| Passphrase KDF | Argon2id v1.3, 64 MiB, t = 3, p = 1, 16-byte salt (crate `argon2` 0.5.3) | ADR-007 |
| Root-key wrap | XChaCha20-Poly1305 (`chacha20poly1305` 0.10.1), AD = CBOR `INIM/dbkey-wrap/v1` | ADR-007 |
| CBOR | deterministic encoding for INIM-own structures; `crates/inim-cbor` (vectors shared with `inimctl.py --selftest`) | ADR-003 accepted |

## Streams (Phase 9, ADR-026)

QUIC without a socket, for `inim-stream`. A contact is the only one who reaches this code,
but he does, so it is watched: the workflow `inim-stream` holds `crates/Cargo.lock` against
the RustSec database with every change of it and once a day (`cargo-audit` 0.23.0, by its hash).

| Crate | Version | Use |
|---|---|---|
| `quinn-proto` | 0.11.19, never lower (RUSTSEC-2026-0523, -0524) | QUIC v1 as a state machine; feature `rustls-aws-lc-rs` only. Apache-2.0 / MIT. Not mended in it: quinn #2785, #3017 and CVE-2026-142232, each kept off in `inim-stream` (ADR-026 decisions 6 to 8) |
| `rustls` | 0.23.49, at least 0.23.46 (RUSTSEC-2026-0349: a downgrade of the post-quantum key exchange) | TLS 1.3 with raw public keys; features `aws_lc_rs`, `std`. Apache-2.0 / ISC / MIT |
| `aws-lc-rs` / `aws-lc-sys` | 1.20.0 / 0.48.0 | `X25519MLKEM768`, Ed25519, AEAD. C and assembly: needs a C compiler and `cmake` to build, no `bindgen` for Linux, Android arm64 and Windows. ISC / Apache-2.0, parts BSD-3-Clause and MIT; nothing under the old OpenSSL licence |
| `bytes` | 1 | what `quinn-proto` hands out |

`ring` is in the lock file through these, but is built for wasm only, so never here. The cross builds of the tests use Ubuntu's mingw-w64 and the Android NDK of
GitHub's runner.

## Protocol profile

| Item | Value |
|---|---|
| App payload | Marmot app event (JSON, Nostr-style id over author, `created_at`, kind, tags, content); chat kind 9; INIM fixes `created_at` at send time (logical message id) |
| Transport binding | INIM I2P binding (ADR-021, [transport-i2p.md](docs/transport-i2p.md)): frames (`inim-wire`, wire version 1, frame size 6 571 B, ≤ 64 fragments), group messages wrapped under the epoch's group-event exporter key (ChaCha20-Poly1305), transport ids recomputed by the receiver, Welcomes inside the I2P session |
| INIM app payloads | Marmot app kind 30078 with a `d` tag (`inim.profile.v1`, …; ADR-003) |
| INIM app components | `0x8001`, `0x8003`, `0x800c` (+ leaf-only `0x8009`); never `0x8004` (set explicitly, `inim-mls` `INIM_APP_COMPONENTS`) |
| Compatibility | content-compatible with Marmot v2; **not** wire-compatible with WhiteNoise clients (different transport) |

## Rust crates (supporting)

Workspace `crates/`. Exact versions are in `crates/Cargo.lock` (committed,
aligned with the MDK tag's lockfile where both use a crate); the direct
dependencies as resolved on 2026-12-14:

| Crate | Version | Use |
|---|---|---|
| `tokio` | 1.52.1 | daemon runtime (inimd only; inim-core is synchronous); `inim-i2cp`'s async clients, behind its feature `client` (2026-12-18: without it `inim-i2cp` has no tokio, as `inim-node` and `inim-transport-api` use it); `inim-transport` (2026-12-19, Phase 4 WP3: one task per local Destination; no new package); feature `process` (2026-12-20, Phase 4 WP5a: `inimd` runs the router as its child; no new package); `inim-mcp` (2026-12-28, Phase 6 P6.5) |
| `clap` | 4.6.1 | CLI / daemon arguments |
| `serde` / `serde_json` | 1.0.228 / 1.0.157 | JSON-RPC (local IPC) |
| `argon2` | 0.5.3 | passphrase KDF |
| `chacha20poly1305` | 0.10.1 | DB-key wrap; group-message wrap of the binding (`inim-mls`) |
| `sha2` | 0.10.9 | migration checksums, transport ids |
| `hkdf` | 0.12.4 | database keys; Encrypted LeaseSet2 keys and blinding seed (`inim-els`) |
| `k256` | 0.14.0 | BIP-340 account identity proofs (`inim-mls`), profile events (`inim-node`), signatures of the contact objects (`inim-wire`, ADR-005; added 2026-12-18, Phase 4 WP4: already locked, no new package in `Cargo.lock`; feature `schnorr`, builds on the MSRV 1.90) |
| `getrandom` | 0.3.4 | key, salt, nonce, token generation |
| `zeroize` / `subtle` | 1.9.0 / 2.6.1 | secret wiping, constant-time compares; `inim-node` wipes the keys of its local Destinations and its credentials held in memory (added 2026-12-18, Phase 4 WP4 patch B1: already locked, no new package in `Cargo.lock`) |
| `rustix` | 1.1.4 | euid, umask, `O_NOFOLLOW`, signals (in tests; `inimd` stops its router with SIGTERM) |
| `rpassword` | 7.5.5 | hidden terminal prompts |
| `tracing` / `tracing-subscriber` | 0.1.44 / 0.3.23 | logs (never secrets) |
| `thiserror` | 2.0.21 | error types |
| `hex` | 0.4.3 | encodings |
| `tempfile` | 3.27.0 | tests only (and `inim-node`'s test-only feature `sim`) |
| `ed25519-dalek` | 3.0.0 | `inim-i2cp`: the I2P Destination's signing key (sig type 7): SessionConfig, plain LeaseSet2 and Datagram2 signatures; verification of received Datagram2 (added 2026-12-17, Phase 4 WP1; the version OpenMLS's RustCrypto provider locks, no new package in `Cargo.lock`) |
| `x25519-dalek` | 3.0.0 | `inim-i2cp`: the Destination's and LeaseSet's X25519 keys (crypto type 4), feature `static_secrets` (added 2026-12-17, same lock rule); `inim-els`: DH client authorisation of the Encrypted LeaseSet2; `inim-wire`: the usable-key rule of the contact objects (top bit, small order; added 2026-12-18, Phase 4 WP4) |
| `curve25519-dalek` | 5.1.0 | `inim-els`: RedDSA key blinding of the Encrypted LeaseSet2 (sig type 11, ADR-018 C-2): scalar arithmetic mod ℓ and point addition; features `alloc`, `zeroize`, `precomputed-tables` (added 2026-12-18, Phase 4 WP2; already locked under `ed25519-dalek`/`x25519-dalek`, no new package in `Cargo.lock`) |
| `rmcp` | **=3.17.1** | `inim-mcp` only: the MCP server, features `server` and `transport-io` and nothing else, so no HTTP, TLS or socket (row MC12; added 2026-12-28, Phase 6 P6.5, ADR-015 §13). Apache-2.0, Rust 1.88, github.com/modelcontextprotocol/rust-sdk tag `rmcp-v3.17.1`. It moves with the protocol, so an exact version. New in `Cargo.lock` with it, all MIT, Apache-2.0 or Unlicense: `dyn-clone`, `equivalent`, `futures` and its eight parts, `indexmap`, `jiff` and its two, `portable-atomic` and `-util`, `ref-cast` and `-impl`, `schemars` and `_derive`, `serde_derive_internals`, `slab`, `tokio-util`, `unicode-general-category` |
| `tokio-util` | 0.7.20 | `inim-mcp`: the cancellation tokens `rmcp` hands out (added 2026-12-28, Phase 6 P6.5) |
| `chacha20` | 0.9.1 | `inim-els`: the two ChaCha20 layers and the client cookies of the Encrypted LeaseSet2 (RFC 7539, counter 1 as i2pd), feature `zeroize` (added 2026-12-18; already locked under `chacha20poly1305`, no new package) |

Test-only tooling: `python3` (standard library only) runs the independent
decoder of the binding vectors (`crates/ci/wire-vectors.py`, test W3) and
that of the stream headers (`crates/ci/stream-vectors.py`, test W6), the independent checker of the contact vectors (`crates/ci/contact-vectors.py`,
test N3; its own CBOR, BIP-340 and Destination code, and the published
BIP-340 vectors of `crates/inim-node/tests/data`). `inim-wire`'s tests use
`inim-i2cp` (dev-dependency) to build the Destinations the vectors name.
The Phase 4 stand job (`p4-stand`) builds the fork's test-hook router and the
stand's `e1-keyhelper` from the pinned i2pd sources with the fork's patches
(as the fork CI does) and reads `i2pd-fork/scripts/` without changing it.
Since WP2 it also builds `crates/inim-els/tests/cxx/els-check.cpp` against
the same `libi2pd.a`: i2pd's own Encrypted LeaseSet2 code as the reference
for `inim-els` (test-only, never shipped).

Every version that ships goes into this file. MSRV 1.90 of the engine-free
crates is checked by the `build-core` workflow (job `msrv`).

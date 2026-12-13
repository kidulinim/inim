# Phase 0 — MDK / OpenMLS / Marmot pins (ADR-001 pinning check)

Register: AC-P0-01 (MDK / OpenMLS pinned with provenance), AC-P0-02 (Marmot
revision pinned with a compatibility review). Lane L3.

**Outcome (2026-12-14):** the owner chose Path 2 (2026-12-13); E-0 passed
locally ([e0-results.md](e0-results.md)); ADR-001 accepted on MDK `v0.23.0`.
The Path 1 pin test `crates/inim-mdk-pin` (rows P1–P5 in §5) was removed with
that decision; its pin check is E0-1a/E0-1b. Sections 1–5 stay as the record
of why Path 1 was closed.

Review date: 2026-12-13 (revised the same day after a second look at the
upstream repositories). Sources: the published crates (`cargo fetch`, the
`Cargo.lock` and `.cargo_vcs_info.json` inside each `.crate`), the OpenMLS
security advisories and the `v0.8` branch of `openmls/openmls`, clones of
`marmot-protocol/marmot` and `marmot-protocol/mdk`.

## 0. The root finding: the engine the spec names is a closed line

Spec v0.11 §4 names MDK as `mdk-core` / `mdk-storage-traits` 0.8 on OpenMLS,
and "Marmot MIP-00..03 at a pinned commit". On **2026-07-02** upstream
replaced both:

- `marmot-protocol/mdk`: commit `9db9dbc0` "Replace MDK workspace with Dark
  Matter code" removed `crates/mdk-core` and the other `mdk-*` crates. The
  repository is now a different engine: `cgka-engine` (OpenMLS group state
  machine with built-in commit convergence), `storage-sqlite` (SQLCipher),
  `traits`, `marmot-session`, `marmot-app`, Nostr transport crates, UniFFI and
  C bindings, `wn` CLI, `wn-agent`. Releases are git tags (`v0.23.0`,
  `64d29df9`, 2026-12-09); `publish = false`, nothing on crates.io. MIT.
  Toolchain at `v0.23.0`: Rust 1.97.1 (master: 1.100.1). OpenMLS pinned to a git commit of `main`
  (`d8f4c85c`) that carries the 0.9.1/0.9.2 fixes and dependency advisories
  no OpenMLS release has together yet.
- `marmot-protocol/marmot`: commit `c47436a6` "Replace Marmot docs with v2
  spec" deleted `00.md`–`05.md`; the MIPs are "deprecated" and replaced by a
  new specification (`mip-coverage.md`).

So **`mdk-core` 0.8.0 (2026-05-04) is the last release of a line that no
longer exists upstream**. It gets no fixes. Every pin decision below has two
consistent answers, one per engine; the two halves must never be mixed:

| | Path 1 — stay on the closed line | Path 2 — move to the current engine |
|---|---|---|
| Engine | `mdk-core` 0.8.0 (crates.io) | MDK `v0.23.0` git tag: `cgka-engine` + `storage-sqlite` (+ `traits`) |
| OpenMLS | 0.8.3 (newest of the 0.8 line) | git `d8f4c85c` as MDK pins it |
| Protocol text | MIP-00..03 at `0a827b7` | Marmot v2 spec at the commit MDK v0.23.0 implements (to be determined) |
| Known open OpenMLS advisories | GHSA-rrmv-c79f-cf5r, GHSA-w62v-gv48-63rh (pre-auth DoS, fixed only in 0.9.0) | none known at review |
| Relay list (§6.1 trap) | mandatory → ADR-020 placeholder | Nostr routing is an optional app component (`0x8004`, "required only for Nostr-routed groups") → no relay list at all |
| Atomic MLS + message (§8.4, ADR-007) | not provided by MDK 0.8 storage; INIM must write its own storage | engine storage shares one connection for MLS and app state by design |
| Commit ordering (§6.7, ADR-004) | INIM writes CR-1…CR-4 itself | engine convergence (formal models, conformance simulator) |
| Cost | small now, growing later (frozen, unpatched) | evaluation first; big unreleased API (a 0.x minor every few days); toolchain 1.97.1 at `v0.23.0`; spec change (v0.12) |

The L3 lane recommends **evaluating Path 2 before Phase 3** (an experiment
like E-1: build `cgka-engine` + `storage-sqlite` at `v0.23.0` with an
in-process transport, 1:1 and group flow, crash injection, no Nostr relay
code linked). Phase 2 code does not depend on the choice except the
`rusqlite` line (0.37 for Path 1, 0.41 for Path 2: one libsqlite3-sys per
build). Until the owner decides, the pin test keeps Path 1 buildable and
honest about it.

## 1. Path 1 pins (what `crates/inim-mdk-pin` checks today)

| Item | DEPENDENCIES.md before | Pin | Why |
|---|---|---|---|
| `mdk-core`, `mdk-storage-traits`, `mdk-memory-storage`, `mdk-sqlite-storage` | 0.8.0 (candidate) | **=0.8.0** | last release of the line; MSRV 1.90 = spec §4 |
| `openmls` | "the version in mdk-core 0.8.0's own lockfile" (= 0.8.1) | **=0.8.3** | newest 0.8 release; inside mdk-core's declared range `^0.8.1`. OpenMLS 0.9.x cannot be used with mdk-core 0.8: Cargo treats 0.9 as incompatible with `^0.8.1`, so MDK would still link 0.8 (and the 0.9 API changed: `max_past_epochs` became `Option`, error variants removed, storage format options) |
| `openmls_traits` / `openmls_rust_crypto` / `openmls_basic_credential` | — | 0.5.0 / 0.5.1 / 0.5.0 | same as mdk-core 0.8.0's lockfile |
| `nostr` | — | 0.44.8 (Cargo.lock) | mdk-core requires `^0.44` |
| `rusqlite` / `libsqlite3-sys` | "set in Phase 2" | **0.37.0 / 0.35.0**, `bundled-sqlcipher` (SQLCipher 4.6.1 community) | forced by mdk-sqlite-storage 0.8.0 (`links = "sqlite3"`) |
| Marmot MIP-00..03 | commit `f825024f…` (2026-11-09) | **`0a827b750b5f20df56dadc2ea8a15cf3aa372704`** (2026-03-31) | the protocol text MDK 0.8.0 implements (§3) |

## 2. OpenMLS advisories against the 0.8 line

The `v0.8` branch has exactly three security merges after 0.8.1: `6beae76b`
(0.8.2, GHSA-gc79), `320494a2` and `d662941b` (0.8.3, GHSA-94v4 and
GHSA-p276). The fixes released with 0.9.0 were **not** backported.

| Advisory | Severity | Fixed in | 0.8.1 | 0.8.3 | Impact for INIM |
|---|---|---|---|---|---|
| GHSA-gc79-23g3-8g52 | High | 0.8.2, 0.9.1 | affected | fixed | unbounded recursion decoding nested extensions: a Welcome/Commit from any contact or member aborts the core |
| GHSA-94v4-rg25-x625 | Moderate | 0.8.3, 0.9.2 | affected | fixed | removed leaf reappears after an external commit (groups that accept external commits) |
| GHSA-p276-g3f3-wwgh | Low | 0.8.3 | affected | fixed | a rejected private message advances the sender ratchet; later messages fail |
| GHSA-rrmv-c79f-cf5r | Moderate | 0.9.0 only | affected | **affected** | out-of-bounds panic while decoding, before authentication → remote DoS |
| GHSA-w62v-gv48-63rh | Moderate | 0.9.0 only | affected | **affected** | quadratic duplicate check while decoding unauthenticated objects → CPU DoS |

In INIM the decoder sees bytes only from authorized I2P peers (Encrypted
LeaseSet, F-4 allowlist), which narrows but does not remove these: any
contact or group member can still crash the core. On Path 1 they stay open
for good.

## 3. Marmot protocol revision on Path 1

At `f825024f` the repository is the v2 spec, which MDK 0.8.0 does not
implement; pinning it as "MIP-00..03" would pin a text the engine does not
follow. Which MIP text MDK 0.8.0 follows (history of `00.md`–`03.md`):

| Commit | Date | MIP change | In MDK 0.8.0? |
|---|---|---|---|
| `b992ca8` | 2026-03-27 | MIP-00: KeyPackage kind 30443 with `d` tag | yes (CHANGELOG #233, P2) |
| `137da0b` | 2026-03-24 | MIP-03: non-admins may commit SelfRemove | yes (#236) |
| `de9453c` | 2026-03-30 | MIP-01/03: admins self-demote before SelfRemove | yes (`groups.rs`) |
| **`0a827b7`** | **2026-03-31** | MIP-03: minimum kind-445 content 28 bytes | yes (`MIN_ENCRYPTED_CONTENT_LEN = 28`) |
| `387fe67` | 2026-04-14 | MIP-01/03: extension **v3** (`disappearing_message_secs`) | **no**: `CURRENT_VERSION = 2` (P2) |
| `21a67b2` | 2026-05-18 | MIP-01: HKDF-SHA256 with empty salt (group image) | no byte change; image path unused by INIM |

"Older" here is not "worse": the pin records which protocol text the engine
in use follows. A newer text needs the newer engine (Path 2).

## 4. [TV] items closed by the pin test (Path 1)

| Spec | Statement | Result |
|---|---|---|
| §6.1 trap | "pass an empty relay list if allowed; otherwise ADR and an undialable value" | MDK 0.8 requires relays: a KeyPackage with an empty `relays` tag is refused; a group created with no relays gives a Welcome the receiver refuses (sender sees success). ADR-020. |
| §4, ADR-007 | "If `mdk-sqlite-storage` can run on SQLCipher, use it [TV]" | It runs on SQLCipher with the same key parameters as the core; the files can be shared. But its connection is private, it issues its own `BEGIN IMMEDIATE` (snapshot, restore, delete) so it cannot run inside an outer transaction, and OpenMLS writes during message processing are separate autocommit statements. See ADR-007. |
| §9.1 | table `messages` | MDK's SQLite schema already has `messages`, `groups`, `welcomes`, …; migration 1 avoids every MDK name. |

## 5. Test rows (criteria fixed before the first CI run)

| Row | Test | Pass criterion |
|---|---|---|
| P1 | `p1_lockfile_matches_pins` | `crates/Cargo.lock` holds exactly one version of each pinned crate, equal to §1; one `nostr` 0.44.x |
| P2 | `p2_marmot_constants` | extension type `0xF2EE`; extension version 2; KeyPackage `mls_ciphersuite` = `0x0001`; a kind-30443 KeyPackage parses back and its credential identity is the 32-byte npub (§5.2) |
| P3 | `p3_one_to_one_with_placeholder_relay` | 1:1 group with Bob's KeyPackage and the placeholder relay; group relays = {placeholder}; Bob accepts the Welcome and decrypts Alice's kind-445 message with the right sender |
| P4 | `p4_empty_relay_list_refused` | an empty-relays KeyPackage is refused (parse and create_group); a group created with no relays produces a Welcome the receiver refuses |
| P5 | `p5_sqlcipher_interop_and_shared_file` | `MdkSqliteStorage::new_with_key` writes an encrypted file with ≥ 1 OpenMLS key package; the core's `Storage::open` opens it with the same key and applies migration 1; MDK and INIM tables coexist; MDK reopens it; a wrong key is refused |

Local run 2026-12-13 (x86_64, rustc 1.97.0 and 1.90.0): P1–P5 PASS; the
whole workspace builds and its 69 tests pass on Rust 1.90.0 (MSRV).
Superseded 2026-12-14 (Path 2): the crate and its rows are gone; E0-1 checks
the new pins.

## 6. Path 2 facts checked locally (2026-12-13)

| Check | Result |
|---|---|
| Version history | `v0.8.0` 2026-05-04 = last `mdk-core`; `v0.9.0` 2026-07-04 = first release of the new engine; then `v0.10.0` (09-16) … `v0.23.0` (12-09): 14 minor releases in under three months, each with an upgrade guide (0.x minors may break the API) |
| Build | `cargo build -p cgka-engine -p storage-sqlite --locked` at `v0.23.0` (`64d29df9`) with Rust 1.97.1: OK (4 min 26 s on 2 cores) |
| Dependencies of engine + storage | no async runtime, no network client, no keyring: `cgka-traits`, OpenMLS `0.10.0-rc.1` (git `d8f4c85c`), `nostr` (identity only), `rusqlite` 0.41.1 with SQLCipher, `hpke-rs`, `chacha20poly1305`. Nostr transport lives in separate crates (`transport-nostr*`) |
| Transport seam | `cgka_traits::TransportPeeler` (wrap/peel group messages), `InboxSealer` (Welcome delivery), `TransportMessage { id, payload, timestamp, causal_deps, source, envelope }`; upstream tests already run the engine with mock peelers |
| Crash safety | `cargo test -p cgka-engine --features test-crash-hooks --test crash_recovery_sqlite`: 21 passed (process kill at fixed crash points over encrypted file-backed SQLite, reopen, hydrate); `--test engine record_write_atomicity`: 48 passed |

Not checked yet (the E-0 evaluation below): running two engines over an INIM
transport with no Nostr crate linked; enrollment with an INIM ContactCard;
Welcome size over I2P datagrams; the convergence rules against ADR-004.

## 7. Evaluation E-0 (lane L3) — done

Fixed as [e0-test-matrix.md](e0-test-matrix.md) before the first run; the
crate is `crates/inim-mls` (named `inim-mls-spike` here first: it is the
crate Phase 3 grows). Results: [e0-results.md](e0-results.md). The outline as
proposed:

1. `crates/inim-mls-spike` depends on `cgka-engine`, `cgka-traits`,
   `storage-sqlite` at `v0.23.0` (git tag, commit pinned in Cargo.lock) and on
   no `transport-nostr*`, `marmot-session` or `marmot-app` crate (checked in
   `cargo tree`).
2. An INIM peeler and sealer over an in-process bus (the stand-in for I2P
   datagrams): Alice creates a 1:1 group, Bob joins by Welcome, messages both
   ways; then a 3-member group with invite and remove; the removed member
   cannot read the next epoch.
3. Two admins commit in the same epoch: all members converge on one branch
   without INIM code (replaces ADR-004's CR-3 if it holds).
4. Process kill during ingest and during send, reopen: no lost or doubled
   message, no epoch applied twice (§8.4), with INIM's transport rows kept by
   event id (ADR-007 option D).
5. No relay list and no `0x8004` component in any group, KeyPackage or
   Welcome the spike creates (ADR-020, Path 2).
6. Size of a Welcome for 2, 32 and 100 members (input for E-10 / §6.3
   fragmentation).

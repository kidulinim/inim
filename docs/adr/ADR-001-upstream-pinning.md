# ADR-001: Upstream pinning

Status: **accepted** — Path 2 chosen by the owner 2026-12-13; E-0 local pass
2026-12-14 ([e0-results.md](../plans/e0-results.md)); the `build-core` CI run
of record closes AC-P0-01/02.

## Context
The spec (§4) requires exact pins for the Marmot engine, OpenMLS, the Marmot
specification revision and the i2pd fork base, tracked in `DEPENDENCIES.md`.
Upstream moves under us.

## Decision

- **Engine: MDK `v0.23.0`** (`marmot-protocol/mdk`, git tag, commit
  `64d29df981a28d20c9280ecf49edb779ec225d73`, MIT): crates `cgka-engine`,
  `cgka-traits`, `storage-sqlite` (and what they bring: `marmot-forensics`,
  `media-store`, `fs-private`). Not on crates.io: pinned by tag in
  `crates/Cargo.toml`, the commit checked by test E0-1a.
- **OpenMLS**: the commit the MDK tag pins (`d8f4c85cd43e8ee62723e4ba1d28ec618dd90562`,
  0.10.0-rc.1). Never upgraded independently of the MDK tag.
- **MDK's `[patch.crates-io]`** mirrored in `crates/Cargo.toml` (a patch in a
  dependency's workspace does not apply to consumers): `libsqlite3-sys` from
  rusqlite `0f1ab7393ae5…` (SQLCipher 4.20.0), `hax-lib-macros` from hax
  `8f9cb576e58f…`. Kept in step with every MDK tag.
- **Nostr library**: the revision the MDK tag uses (`nostrdevkit/nostr`
  `4904ffb85f60…`, 0.45.7); the INIM core uses the same one, so the build has
  one `nostr`. Protocol library only — no relay, pool or SDK crate (E0-1b).
- **Toolchain**: the MDK tag's (1.97.1, `crates/rust-toolchain.toml`).
  Engine-free crates keep MSRV 1.90.
- **Marmot specification**: v2. MDK does not state which spec commit a tag
  implements; INIM reads the spec at `487afcd1a8e32a7a256a3f701fba23275f381f5f`
  (the last commit before the tag) and diffs it on every tag move. Not a
  conformance claim.
- **i2pd fork base: i2pd-hardened 3.0.0.1-hardened3** (since 2026-12-29;
  owner decision 2026-12-24; before: 2.61.0, owner decision 2026-11-14): the project's public
  build of i2pd, upstream's release 3.0.0.1 with later corrections, pinned by
  commit. The I2CP option names and Datagram2/3 (proto 19/20) handlers were
  verified present in its sources (docs/verification/i2pd-3.0.0.1-base.md); why
  and what changed: docs/plans/i2pd-base-3.0.0.1.md.

### Why Path 2 (history)
The 2026-11-14 pins (`mdk-core` 0.8.0, OpenMLS 0.8.x, Marmot commit
`f825024f`) did not fit together: on 2026-07-02 upstream replaced `mdk-core`
by a new engine and the MIPs by the v2 spec, so 0.8.0 is the last release of
a closed line (OpenMLS advisories GHSA-rrmv-c79f-cf5r and GHSA-w62v-gv48-63rh
fixed only in 0.9.0, not backported; Nostr relay fields required in group
data). Review: [p0-pins.md](../plans/p0-pins.md). Path 1 (stay) is closed.

## Moving the pin
A new MDK tag is adopted only with: the tag's changelog and breaking-change
list reviewed; `[patch.crates-io]` and the toolchain mirrored; the spec diff
from the previous reading base; E-0 rows rerun (all must pass); the §15
compatibility tests. Commit and tag recorded in `DEPENDENCIES.md`.

## Consequences
- The engine API moves between tags (breaking changes are listed per tag;
  WhiteNoise follows them). INIM keeps all engine calls in `crates/inim-mls`
  so a tag move touches one crate.
- License audit: MDK/OpenMLS are MIT [V]; do NOT copy code from whitenoise-rs
  (AGPL-3.0).

## Verification
- E0-1a/E0-1b (lockfile sources, one `nostr`, one `libsqlite3-sys`, no
  transport or relay crate, no async runtime in the engine closure).
- E0-2…E0-6 behaviour over INIM's transport stand-in ([e0-test-matrix.md](../plans/e0-test-matrix.md)).

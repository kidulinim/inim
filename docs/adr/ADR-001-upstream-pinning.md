# ADR-001: Upstream pinning

Status: draft (Phase 0) — decide before Phase 1; pinning check done 2026-12-13, amendment proposed (below)

## Context
The spec (§4) requires exact pins for MDK, OpenMLS, the Marmot MIP commit and the i2pd fork base, tracked in DEPENDENCIES.md. MIPs are in "Review" status; upstream moves under us.

## Decision (confirmed 2026-11-14)
- mdk-core 0.8.0 + mdk-storage-traits 0.8.0 (crates.io).
- openmls: the version resolved by mdk-core 0.8.0's own dependency tree (0.8.1 at spec review; 0.9.2 exists). Do not upgrade openmls independently of mdk-core.
- Marmot protocol: commit f825024f7eb92157d12a0b8985bc6c5db5531d6d (master @ 2026-11-09). Diff MIPs on every upgrade.
- i2pd fork base: **2.61.0** (owner decision). The I2CP option names and Datagram2/3 (proto 19/20) handlers were then verified present in the 2.61.0 sources (docs/verification/i2pd-2.61.0-phase0.md). `i2cp.leaseSetSecret` is absent in 2.61.0 — out of scope unless the fork adds it.

## Proposed amendment (2026-12-13, lane L3 pinning check — owner decides)

Pinning check: `crates/inim-mdk-pin` (tests P1–P5), review
[p0-pins.md](../plans/p0-pins.md).

**Root finding.** On 2026-07-02 upstream replaced both pinned artifacts:
`marmot-protocol/mdk` dropped the `mdk-core` crates for a new engine
(`cgka-engine`, `storage-sqlite`, …; releases as git tags, `v0.23.0` on
2026-12-09, not on crates.io), and `marmot-protocol/marmot` replaced the MIPs
by a v2 spec. `mdk-core` 0.8.0 is the last release of a closed line.

Decision needed — choose one path, never mix its halves:

1. **Stay on the closed line**: `mdk-core` =0.8.0, `openmls` =0.8.3 (the
   newest 0.8 release, inside mdk-core's `^0.8.1`; 0.8.1 is affected by
   GHSA-gc79-23g3-8g52, High), MIP-00..03 at `0a827b7` (the text MDK 0.8.0
   implements; `f825024f` is the v2 spec). Open for good: GHSA-rrmv-c79f-cf5r
   and GHSA-w62v-gv48-63rh (pre-auth DoS, fixed only in OpenMLS 0.9.0, not
   backported). ADR-020 placeholder needed; ADR-007 option A.
2. **Move to the current engine** (recommended for evaluation): MDK `v0.23.0`
   tag (`cgka-engine` + `storage-sqlite`), its pinned OpenMLS commit, the
   Marmot v2 spec commit it implements. Needs: an evaluation experiment before
   Phase 3 (transport-agnostic use without Nostr relays, crash injection),
   spec v0.12 (§4 stack, toolchain 1.97.1 at `v0.23.0`, §6 profile, §9.1 tables, ADR-004 rules
   replaced by engine convergence), git-tag pinning instead of crates.io.

The pin test keeps Path 1 buildable until the owner decides; Phase 2 code is
independent of the choice except the `rusqlite` line.

## Consequences
- Every upgrade needs the §15 compatibility tests first.
- License audit: MDK/OpenMLS are MIT [V]; do NOT copy code from whitenoise-rs (AGPL-3.0).

## Verification
- `cargo build` of an mdk smoke test on MSRV 1.90.
- MIP diff between pinned commit and previous pin goes into the PR description.

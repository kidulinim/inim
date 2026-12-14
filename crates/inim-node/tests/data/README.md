# Test data of the Phase 3 tests

| File | Source | License |
|---|---|---|
| `bip340-test-vectors.csv` | bitcoin/bips, `bip-0340/test-vectors.csv`, line ends LF here (the published file has CRLF; `x1_bip340` checks sha256 `34c9d1d9c3a88d524bc80778540dc43f8306ec249a7485293063c376db851c2d` of the CRLF form) | BSD-2-Clause (BIP 340) |
| `mdk-v0.23.0-current-profile-required-set.v1.json` | marmot-protocol/mdk `v0.23.0` (`64d29df9`), `crates/cgka-conformance-simulator/vectors/current-profile-required-set.v1.json`, unchanged | MIT (MDK) |
| `mdk-v0.23.0-vectors.tsv` | generated from the same directory: each scenario vector, its profile, and whether `x3_mdk_vectors` runs it | — |

Used by `x1_bip340` and `x3_mdk_vectors` (docs/plans/p3-test-matrix.md, D08).

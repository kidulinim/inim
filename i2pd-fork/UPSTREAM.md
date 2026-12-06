# i2pd fork — upstream pin and rebase rules

## Pinned upstream base

- Repository: `https://github.com/PurpleI2P/i2pd`
- Tag: **2.61.0** (owner decision 2026-11-14)
- Commit: **635b013a612ff47278ef02acf8580a28e10e26c5** — the commit the annotated
  `2.61.0` tag points at (tag object `4fef5596f366be4b174a4d090d118e7679707a38`).
  CI clones this exact commit; GitHub archive tarballs are not byte-stable, so
  the pin is by commit, not by archive hash.
- Source-level verification of I2CP option names (Appendix B) and Datagram2/3
  presence (F-9): [docs/verification/i2pd-2.61.0-phase0.md](../docs/verification/i2pd-2.61.0-phase0.md).

## Patch series

Applied in numeric order with `git am` (see [README.md](README.md#patch-series)):

1. `0001` — F-1 key ring, fail-closed policy, revocation of cache and sessions; unit test.
2. `0002` — F-11 I2CP lookup of blinded (b33) destinations; `i2cp.leaseSetPrivKey` refused.
3. `0003` — E-1 test-only hooks (`INIM_TEST_HOOKS`); unit test.
4. `0004` — F-4 inbound allowlist by ECIES-X25519 static key; unit test.
5. `0005` — F-4 test-only allowlist control (`INIM_TEST_HOOKS`).

Each patch builds on its own on top of the previous ones and is covered by a
test. Next: per ADR-018 and the Phase 1 plan (F-5/F-8 or F-2/F-3).

## Rules (F-10)

- A patch is done when its behaviour is implemented, built and covered by a
  test, and CI is green with valid evidence on that commit (validators V1–V8,
  see [README.md](README.md#ci-and-evidence)).
- Patches apply with `git am`, in order, without fuzz.
- An upstream upgrade is one dedicated change: new pin here and in
  `scripts/apply-patches.sh`, regenerated patches, §15 compatibility tests green,
  and a note on what changed upstream in the code our patches touch.

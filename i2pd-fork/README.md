# INIM i2pd fork

Patch series for `PurpleI2P/i2pd` on the pinned base (see [UPSTREAM.md](UPSTREAM.md)
and [DEPENDENCIES.md](../DEPENDENCIES.md)), implementing the fork requirements of
the specification (Appendix A).

## Why a fork

Stock i2pd has `i2cp.leaseSetPrivKey`: one client-auth key per session. INIM needs
one credential per contact, revocable at runtime, and I2CP must be able to resolve
Secret (b33) destinations. The fork adds that and hardens I2CP access.

## Patch series

| Patch | Requirement | Content | Tests |
|---|---|---|---|
| `0001` | F-1 | Key ring per remote Destination, keyed by the blinded identity `SHA256(sigtype ‖ signing pubkey)` (what a b33 carries), never by the rotating store hash. Copies under a mutex, zeroized on removal. No legacy shared-key mode; a missing entry means decrypt without a key (fail closed, ADR-019); a remote LS2 without per-client auth is rejected. `RemoveKeyRingKey` evicts the cached LeaseSet (ident and store hash) and revokes the peer's ECIES-X25519 sessions and tag sets (`RevokeECIESx25519Session`). Revoke-path operations run in the destination thread (ADR-008). | `tests/test-keyring-revocation`; E-1 cases 2–5, 7 |
| `0002` | F-11 | I2CP `HostLookup` of a blinded (b33) name via `RequestDestinationWithEncryptedLeaseSet` on the session's own destination and key ring; resolved identity returned in `HostReply`; decryption failure → immediate null reply. `CreateSession` with `i2cp.leaseSetPrivKey` is refused. | E-1 cases 1–6 |
| `0003` | — (test only) | E-1 hooks compiled only with `-DINIM_TEST_HOOKS`: key-ring preload (`inim.test.keyring`) and live key removal (`inim.test.keyremove`), see [design note](../docs/plans/e1-test-hook-design.md). Absent from regular builds (CI checks with `nm`). | `tests/test-keyring-preload`; all E-1 cases |

## Requirements status (Appendix A)

| ID | Status |
|---|---|
| F-1 | done — patch 0001, verified by E-1 |
| F-11 | done — patch 0002, verified by E-1 |
| F-2 / F-3 | scope depends on ADR-018: over I2CP the core builds and pads the Encrypted LeaseSet; these apply only to the embedded `ClientDestination` path |
| F-4 | next — design in [f4-interception-point.md](../docs/plans/f4-interception-point.md) |
| F-5 … F-8 | not started |
| F-9 | not started — Datagram2/3 handlers exist in upstream `DatagramDestination`, but `I2CP.cpp` has no protocol dispatch |
| F-10 | in progress — pinned base, maintained series and CI done; reproducible builds and Android JNI target pending |

## Layout

- `patches/` — the series, applied in order with `git am` on the pinned base.
- `scripts/apply-patches.sh` — sequential `git am`; prints `OK: N patch(es) applied` and the applied ids.
- `scripts/ci-evidence.sh` — validates a run and records it in the `ci-evidence` branch.
- `scripts/e1-*.sh`, `e1-probe.py`, `e1-keyhelper.cpp`, `ci-e1-cases.sh` — the E-1 stand and runner.
- `UPSTREAM.md` — pinned base and rebase rules.

## Building

```bash
git clone https://github.com/PurpleI2P/i2pd.git i2pd-src
cd i2pd-src
git checkout 635b013a612ff47278ef02acf8580a28e10e26c5   # pinned commit
bash ../i2pd-fork/scripts/apply-patches.sh
make -j"$(nproc)"                                        # regular build
# test-hook build for E-1:
#   make clean && make -j"$(nproc)" NEEDED_CXXFLAGS="-DINIM_TEST_HOOKS"
cd tests && make test-keyring-revocation test-keyring-preload \
  && ./test-keyring-revocation && ./test-keyring-preload
```

Requires a C++20 compiler, Boost (program_options), OpenSSL, zlib.

## CI and evidence

Workflow `build-i2pd-fork` (manual `workflow_dispatch`): job `build` applies the
series, builds regular and test-hook images and runs the unit tests; job `e1`
builds the test-hook image and runs the E-1 suite (10 modes). Each run is
recorded in the `ci-evidence` branch under `runs/<commit>/` with a `STATUS.md`
index. A run counts only if the validators pass:

- V1 — `OK: N patch(es) applied` with N = number of files in `patches/`
- V2 — both unit-test markers present
- V3 — no `No rule to make target`
- V4 — `Applying:` count equals N
- V5 — every patched source file compiled
- V6 — hook symbols absent in the regular build, present in the test-hook build
- V7 — each E-1 case's server identity matches its `srv.log`
- V8 — each E-1 case has its required marker lines and no FAIL line

A workflow that is green while a validator fails is recorded as `invalid`.

## Test-only key-ring preload

The preload file contains client-auth private keys. Use it only on the E-1 test
network. Strict parsing: any broken or wrong-length base64 value invalidates the
whole entry; one summary log line, no key material. The decoded key copy and the
parsed tree are not zeroized after loading — acceptable for test code only.

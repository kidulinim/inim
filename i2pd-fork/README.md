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
| `0004` | F-4 | Inbound allowlist by the sender's ECIES-X25519 static key, gated in `HandleNewIncomingSession` after the static key is decrypted and before the payload: anonymous (zero-key) and unknown senders dropped; an allowlisted key is accepted only after the payload AEAD succeeds; ElGamal/AES new sessions dropped when enabled. No reply on drop; counters per reason, at most one log line per 60 s. `RemoveAllowedStaticKeys` revokes the sessions and tag sets keyed by the removed keys. Options `inim.allowlist`, `inim.allowlist.key.nnn`. [Design](../docs/plans/f4-interception-point.md). | `tests/test-allowlist`; stand modes `f4allow`, `f4deny`, `f4revoke` |
| `0005` | — (test only) | F-4 hook compiled only with `-DINIM_TEST_HOOKS`: live allowlist add/remove through the trigger file `inim.test.allowlistctl`, one log line with allowed keys and ECIES sessions before/after. | `f4revoke` |
| `0006` | F-4 | The allowlist options are read by `LeaseSetDestination`, so I2CP sessions (`I2CPDestination`, the INIM path) get them; before, only `ClientDestination` read them ([ADR-018](../docs/adr/ADR-018-encrypted-leaseset-construction.md), fact 5). | `tests/test-allowlist` check 5; `elsdeny` |
| `0007` | F-12 | I2CP ingestion of an Encrypted LeaseSet2 built and signed by the client with per-client DH auth (ADR-018). The router reads the inner layer with the session's ECIES-X25519 LeaseSet key, which the client lists as one client-auth entry (self entry). It accepts only if: the outer signature and this identity's blinded key for the published UTC day verify, the expiry stays within that day, the inner layer is a standard LS2 of this identity listing the session key, and per-client auth is present when required. The store hash is that day's; otherwise nothing is published. A not-newer `published` is refused. Option `inim.requireClientAuthLeaseSet` refuses every other LeaseSet type. | `tests/test-i2cp-els` (L1–L10, I1–I5); `els1`, `els2`, `elsdeny`, `elsrevoke` |

## Requirements status (Appendix A)

| ID | Status |
|---|---|
| F-1 | done — patch 0001, verified by E-1 |
| F-11 | done — patch 0002, verified by E-1 |
| F-2 | ADR-018: fork part = republish acceptance (F-12, `elsrevoke`) and the confirmation event (with F-5); the client list is built by the core |
| F-3 | ADR-018: done by the core (padding buckets from E-6); nothing in the fork |
| F-4 | done — patch 0004, verified by CI run [47668564077](https://github.com/kidulinim/inim/actions/runs/47668564077): 13/13 modes PASS ([criteria](../docs/plans/f4-test-matrix.md), [results](../docs/plans/f4-results.md)); options for I2CP sessions: patch 0006, verified by CI run [47778299808](https://github.com/kidulinim/inim/actions/runs/47778299808) (17/17 modes) |
| F-5 … F-8 | not started |
| F-9 | not started — Datagram2/3 handlers exist in upstream `DatagramDestination`, but `I2CP.cpp` has no protocol dispatch |
| F-10 | in progress — pinned base, maintained series and CI done; reproducible builds and Android JNI target pending |
| F-12 | done — patch 0007 (ADR-018, accepted 2026-12-07 by the owner), verified by CI run [47778299808](https://github.com/kidulinim/inim/actions/runs/47778299808): 17/17 modes PASS ([criteria](../docs/plans/adr018-test-matrix.md), [results](../docs/plans/adr018-results.md)) |

## Layout

- `patches/` — the series, applied in order with `git am` on the pinned base.
- `scripts/apply-patches.sh` — sequential `git am`; prints `OK: N patch(es) applied` and the applied ids.
- `scripts/ci-evidence.sh` — validates a run and records it in the `ci-evidence` branch.
- `scripts/e1-*.sh`, `e1-probe.py`, `e1-keyhelper.cpp`, `ci-e1-cases.sh` — the stand and runner: E-1 modes, the F-4 modes `f4allow`, `f4deny`, `f4revoke`, and the ADR-018 modes `els1`, `els2`, `elsdeny`, `elsrevoke` (srv's Destination as an I2CP session that builds its Encrypted LeaseSet2; `e1-keyhelper build-els` stands in for the core).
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
cd tests && make test-keyring-revocation test-keyring-preload test-allowlist \
  && ./test-keyring-revocation && ./test-keyring-preload && ./test-allowlist
```

Requires a C++20 compiler, Boost (program_options), OpenSSL, zlib.

## CI and evidence

Workflow `build-i2pd-fork` (manual `workflow_dispatch`): job `build` applies the
series, builds regular and test-hook images and runs the unit tests; job `e1`
builds the test-hook image and runs the stand suite (17 modes: 10 E-1, 3 F-4, 4 ADR-018). Each run is
recorded in the `ci-evidence` branch under `runs/<commit>/` with a `STATUS.md`
index. A run counts only if the validators pass:

- V1 — `OK: N patch(es) applied` with N = number of files in `patches/`
- V2 — all four unit-test markers present (key-ring revocation, preload, allowlist, I2CP Encrypted LeaseSet)
- V3 — no `No rule to make target`
- V4 — `Applying:` count equals N
- V5 — every patched source file compiled
- V6 — hook symbols (`0003`, `0005`) absent in the regular build, present in the test-hook build
- V7 — each stand mode's server identity matches its `srv.log` (ADR-018 modes: the store hash derived from `srv.keys` matches the F-12 accept line)
- V8 — each stand mode has its required marker lines and no FAIL line

A workflow that is green while a validator fails is recorded as `invalid`.

## F-4 allowlist configuration

```ini
# I2CP session options (patch 0006; the INIM path) or a tunnels.conf section
inim.allowlist = true
inim.allowlist.key.000 = <sender ECIES-X25519 static public key, base64, 32 bytes>
inim.allowlist.key.001 = ...
```

Default is off (upstream behaviour). A value that is not 32 non-zero bytes is
ignored and logged without the value; that sender stays refused. Runtime
changes go through `AddAllowedStaticKeys` / `RemoveAllowedStaticKeys`; the
control-channel command comes with F-8.

## F-12: an Encrypted LeaseSet2 built by the client (ADR-018)

The core answers every RequestVariableLeaseSet (within 10 s, or the router ends
the session), and republishes on its own whenever the client list changes or a
new UTC day begins, with a CreateLeaseSet2 of store type 5:

- inner standard LS2 signed with the Destination key, flag published-encrypted,
  the router's leases, the session's ECIES-X25519 key;
- DH client auth: the contacts, **the session's own X25519 LeaseSet key (self
  entry)** and padding entries, in random order;
- `published` strictly increasing; expiry no later than the next 00:00 UTC;
- the X25519 private key in the CreateLeaseSet2 key list.

Session option `inim.requireClientAuthLeaseSet = true` makes the router refuse
any other LeaseSet from that session. A refused LeaseSet is never published;
the router logs `I2CP: F-12: ... refused, not published: <reason>`.

## Test-only key-ring preload

The preload file contains client-auth private keys. Use it only on the E-1 test
network. Strict parsing: any broken or wrong-length base64 value invalidates the
whole entry; one summary log line, no key material. The decoded key copy and the
parsed tree are not zeroized after loading — acceptable for test code only.

# F-4 results — inbound allowlist by ECIES-X25519 static key

**Verdict: IMPLEMENTED — VERIFICATION PENDING.** All criteria pass locally; the
CI run of record is still to be added below ("Evidence of record").
Specification: v0.11, Appendix A F-4. Criteria: [`f4-test-matrix.md`](f4-test-matrix.md)
(fixed before the first run). Design: [`f4-interception-point.md`](f4-interception-point.md).

| Field | Value |
|---|---|
| i2pd base | 2.61.0, commit `635b013a612ff47278ef02acf8580a28e10e26c5` (pinned) |
| Fork patches | `i2pd-fork/patches/0001–0005`; F-4 = `0004`, test-only control = `0005` |
| Builds | regular (no hook symbols, `nm`) and `-DINIM_TEST_HOOKS` |
| Unit test | `tests/test-allowlist` (U1–U9), both builds |
| Stand | E-1 loopback network (netid 77, 2 floodfills, `srv`, `cli`); srv's server tunnel with `inim.allowlist = true` and one `inim.allowlist.key.000`; the probe's LeaseSet X25519 key generated before the stand |
| Runner | `ci-e1-cases.sh` (13 modes: 10 E-1 + `f4allow`, `f4deny`, `f4revoke`); rule self-test `e1-selftest.sh` (108 checks) |
| Evidence | CI job `e1`; raw logs in the `ci-evidence` branch, `runs/<commit>/e1/<run-id>/<mode>-<time>/` |

## Evidence of record

| Run | Code | Result |
|---|---|---|
| CI `e1` run — *to be added by the first run on the F-4 commit* | | |
| Local, emulated workflow (2026-12-06): `build` and `e1` job steps run verbatim from `build-i2pd-fork.yml`, then `ci-evidence.sh` with `PUSH=0` | the F-4 commit | **13/13 modes PASS** (10 E-1 + 3 F-4), validators V1–V8 ok (`evidence validation PASS`), suite 61 min; selftest `ALL PASS (108)`; unit tests pass in both builds |

## Level 1 — unit test

`test-allowlist: all checks passed` in the regular and the test-hook build.

| # | Result |
|---|---|
| U1 | disabled: New Session and anonymous New Session delivered |
| U2 | unknown key: no session, no payload, `not_allowlisted` 1 |
| U3 | anonymous: no payload, `anonymous` 1 |
| U4 | allowlisted key claimed without its private key: no session, no payload, `auth_failed` 1 |
| U5 | allowlisted key: session registered, payload delivered |
| U6 | `RemoveAllowedStaticKeys` → 1; session gone; next New Session from that key dropped (`not_allowlisted` +1) |
| U7 | key re-added: accepted |
| U8 | ElGamal/AES new session: dropped, `elgamal` 1, no payload |
| U9 | `inim.allowlist=true/false`; a malformed key ignored, sender refused |

Mutation check before acceptance — each mutant makes the test fail:
M1 gate removed, M2 no revocation in `RemoveAllowedStaticKeys`, M3 no ElGamal
drop, M4 anonymous New Session let through the gate.

## Level 2 — stand modes

Observed in the local emulated run (all three modes: C1 `srv allowlist enabled with 1 key`,
C2 resolve `result=0` with srv's identity, V7 identity match, no secret material).

| Mode | Criterion | Observed |
|---|---|---|
| `f4allow` | 1 SYN answered | `established=True`, reply in the same second |
| | 2 send1 received | srv receipt in `[send1 .. +15 s]` |
| | 3 no drop line | `drop_report[syn..]: lines=0` |
| `f4deny` | 1 SYN not answered | `established=False` within 30 s |
| | 2 drop line after the SYN | `lines=1 not_allowlisted=1 anonymous=0 elgamal=0 auth_failed=0` |
| | 3 no receipt of send1 | 0 in `[send1 .. +15 s]` |
| | 4 at most 3 drop lines | 1 |
| | 5 no per-packet failure lines | 0 |
| `f4revoke` | 1 session A, send1 received | `established=True`; 1 receipt in `[send1 .. +15 s]` |
| | 2 hook line | `keys=1 for=8iMZOu5Q allowed=1->0 ecies_sessions=1->0` (exactly one line) |
| | 3 no receipt after removal | 0 in `[removal .. +30 s]` |
| | 4 session B | resolve `result=0`, identity == srv; SYN not answered; drop line after the removal `not_allowlisted=1` |
| | 5 no receipt of send3 | 0 in `[send3 .. +15 s]` |

## Regression

All ten E-1 modes (`case1`…`case7`, `case4nc`, `case5nc`) PASS on the same build in the same run; the allowlist is off by default and none of them sets it.

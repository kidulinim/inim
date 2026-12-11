# F-8 results — I2CP and the control channel over local sockets

**Verdict: PASSED.** Every criterion passes; the CI run of record is below.

- **Design:** [`f8-control-channel.md`](f8-control-channel.md).
- **Criteria:** [`f8-test-matrix.md`](f8-test-matrix.md), fixed before the first run.

| Field | Value |
|---|---|
| i2pd base | 2.61.0, commit `635b013a612ff47278ef02acf8580a28e10e26c5` (pinned) |
| Fork patches | `i2pd-fork/patches/0001–0008`; F-8 = `0008` |
| Unit tests | `tests/test-cbor` (K1–K9), `tests/test-control` (C1–C9), `tests/test-i2cp-unix` (U1–U6); both builds |
| Stand | E-1 loopback network (netid 77). In `ctl1` and `ctl2` the routers with I2CP listen only on Unix sockets in a `0711` directory under `/tmp`, with the control channel next to them; no TCP listener, no key-ring preload, no test trigger file. All other modes set `i2cp.tcp = true` and keep their TCP port. |
| Runner | `ci-e1-cases.sh`, 19 modes: 10 E-1, 3 F-4, 4 ADR-018, 2 F-8. Rule self-test `e1-selftest.sh`: 124 checks. |
| Client | `i2pd-fork/scripts/inimctl.py` (CBOR profile and framing, stdlib only), used by `e1-probe.py` |
| Evidence | CI job `e1`; raw logs in the `ci-evidence` branch, `runs/<commit>/e1/<run-id>/<mode>-<time>/` |

## Evidence of record

| Run | Code | Result |
|---|---|---|
| CI [47875968196](https://github.com/kidulinim/inim/actions/runs/47875968196) (run of record) | `4d4732682fed3596b6f2a10b594064703e708445` | `success`. **19/19 modes PASS**, V1–V8 ok. `build` 10 min, `e1` 86 min (2026-12-07 17:12–18:49 UTC). Evidence: `runs/4d4732682fed3596b6f2a10b594064703e708445/e1/47875968196-1/`. |
| Local, emulated workflow (2026-12-07) | the F-8 commit | 19/19 modes PASS, V1–V8 ok, `evidence validation PASS`; see below |

## Level 1 — unit tests

`test-cbor`, `test-control`, `test-i2cp-unix: all checks passed`; the four
earlier fork tests still pass.

| # | Result |
|---|---|
| K1–K3 | RFC 8949 App. A vectors encode, decode and re-encode byte-identically; map keys come out as `a, b, aa` |
| K4–K9 | Refused: non-shortest arguments (integer, length, count), indefinite lengths, unsorted / duplicate / non-text keys, tags, floats, `undefined`, simple values, invalid UTF-8 (overlong, surrogate, > U+10FFFF, truncated), depth 9, 1 025 entries, trailing and truncated input; the encoder also refuses depth 9 |
| C1 | `hello v=1` → `v=1`, `impl=i2pd-inim`, the six operations |
| C2 | No hello → `hello_required`, `v=2` → `version`; both closed |
| C3 | Length 0, length 65 536, unsorted keys, non-shortest length → `bad_frame`, closed |
| C4 | `unknown_op`, `unknown_dest`, missing / extra / short arguments → `bad_args`; the connection stays open |
| C5 | `keyring.set` puts the key into the destination's key ring; `keyring.remove` removes it (`removed=true`, `ecies_sessions` [n, m]); a zero key → `bad_args` |
| C6 | `allowlist.set` / `add` (2) / `remove` (1) → enabled, `allowed=2`, `allowed=1` + `revoked`; `status` with `enabled`, `keys=1`, four drop counters |
| C7 | Peer uid ≠ allowed uid → closed before any reply |
| C8 | Two requests in flight → both answered with their ids |
| C9 | Log captured (InimControl lines present); no key in base64, hex or as a prefix |
| U1, U6 | Unix socket mode `0600`; GetDate → SetDate; another peer uid → closed, no SetDate |
| U2 | `AdoptSocket` with a `socketpair` end: GetDate → SetDate |
| U3, U4 | A regular file at the path → throws, file untouched; a stale socket is replaced; a live one → the second server throws, the first keeps working |
| U5 | Listen policy: enabled without `i2cp.unixsocket` and without `i2cp.tcp` → refused |

Mutation check before acceptance. Each mutant makes a test fail, at the
assertion named:

| Mutant | Change | Caught by |
|---|---|---|
| M1 | The decoder accepts a non-shortest integer | K4 (`1817`) |
| M2 | The decoder accepts unsorted keys | K6, C3 |
| M3 | No peer-uid check (control / I2CP) | C7 / U6 |
| M4 | Socket file without the mode restriction | U1 |
| M5 | Unknown request keys ignored | C4 |
| M6 | `keyring.remove` without `RemoveKeyRingKey` | C5 |
| M7 | Listen policy allows TCP without `i2cp.tcp` | U5 |

Found by the first unit runs and fixed before any stand run:

- **No work guard in embedded mode.** With no Unix path (adopted sockets
  only) the control server had no pending accept, so its thread left
  `run ()` at once and adopted connections were never served. `test-control`
  hung on C1/C2; the server now keeps a work guard.
- **Test vector.** C3's "unsorted keys" first used `{"t", "id"}`, which is the
  canonical order (shorter key first); replaced by `{"id", "t"}`. The
  criterion did not change.

Found by the first clean build:

- **Static link order.** With the codec in `libi2pd`, a clean build failed to
  link: nothing in `libi2pd` references it, and the daemon links `libi2pd.a`
  before `libi2pdclient.a`. The codec moved to `libi2pd_client` next to its
  only user.
- A router built from mixed objects (a header changed, dependants not rebuilt)
  crashed at shutdown. A clean build does not. The fork README now says to
  `make clean` after header changes.

## Level 2 — stand modes, local runs (2026-12-07)

First run of each mode, regular build, after the criteria were written.

### `ctl1` — PASS (2 min 43 s)

| # | Result |
|---|---|
| 0 | No `inim.test.*` in `cli`'s config |
| S1 | `cli.log`: `I2CP: listening on unix socket`, no `Starting I2CP at`; TCP 7654 refused |
| S2 | I2CP and control sockets `0600` |
| S3 | As `nobody`: `EACCES` on both (file layer); with the file opened to `0666` for the check, the router closed both connections without a reply and logged `peer uid 65534` (peer-uid layer); mode back at `0600` |
| S4 | `hello` → `v=1 impl=i2pd-inim ops=6` |
| 1 | Resolve before any key: `result=1`, `F-1: no key ring entry` |
| 2 | `keyring.set` (dest = the probe's session, static = srv's LeaseSet key): ok, `InimControl: keyring.set for <session>.b32.i2p -> ok` |
| 3 | Resolve: `result=0`, identity = `srv.keys` |
| 4 | Streaming SYN answered |
| 5 | `keyring.remove`: `removed=true`, `ecies_sessions` 1 → 0 |
| 6 | Resolve: `result=1` |
| 7 | `status`: `ready=true` |
| V7 | `srv_identity` = `Local address` in `srv.log` |

### `ctl2` — PASS (4 min 14 s)

| # | Result |
|---|---|
| 0 | No `inim.test.*` in `srv`'s or `cli`'s config; no option-driven allowlist line in `srv.log` |
| S1–S4 | As in `ctl1`, for `srv` (TCP 7655 refused) and `cli` |
| C1-like | Two accepted Encrypted LeaseSets, both under `srv.keys`' store hash of the day; type 5 on 2/2 floodfills |
| 1 | `allowlist.set` → `enabled=true`; `allowlist.add` → `allowed=1`; InimControl line for the owner session in `srv.log` |
| 2 | `ctl2-ping` reached the owner, `ctl2-pong` reached the client |
| 3 | `allowlist.remove` → `allowed=0`, `revoked=1`, `ecies_sessions` 1 → 0 |
| 4 | Session B (same static key, key ring set over `cli`'s channel) resolved; `ctl2-ping2` not received in 30 s; `status` → `not_allowlisted=1` |
| 5 | `srv.log` from ping2: `lines=1 not_allowlisted=1`, 0 per-packet failure lines |
| V7 | `srv_store_hash` = the F-12 accept line |

### Full suite, emulated workflow (2026-12-07)

The `build` and `e1` job steps were run verbatim from `build-i2pd-fork.yml`;
`ci-evidence.sh` then ran with `PUSH=0`.

- `build`: patches 8/8 applied; both builds clean; the seven unit tests pass in
  both builds; V1–V6 ok.
- `e1`: selftest `ALL PASS (124)`; **19/19 modes PASS** (10 E-1, 3 F-4,
  4 ADR-018, 2 F-8); the suite took 79 min (12:58–14:17 UTC). V7 and V8 ok,
  `evidence validation PASS`.
- The 17 earlier modes ran with `i2cp.tcp = true` in the stand config (the
  only change to them) and passed unchanged.

After this run two lines changed, both re-checked locally (`test-i2cp-unix`,
`test-control`, `ctl1`, `ctl2` PASS):

- the fork initialises the peer uid before logging a refused adopted socket;
- the probe starts the `nobody` check with `python3 -I` in `/`, so the other
  user does not need to read the working directory (CI runners).

## Pre-push check (coder, proot on Android)

- **Commit and environment:** `4d4732682fed3596b6f2a10b594064703e708445` (tree `c28803daaa99aba03e1a8d9e7e8caeae3a63b5f5`), fork built on the pinned `635b013a` with patches 0001–0008, regular and `-DINIM_TEST_HOOKS` builds (`rc=0`); standalone Ubuntu (proot) on Android.
- **Results:** `e1-selftest.sh` **ALL PASS (124)**; 7/7 unit tests `all checks passed` (keyring-revocation, keyring-preload, allowlist, i2cp-els, cbor, control, i2cp-unix); `e1-run.sh case1` RC=0; `ctl1` and `ctl2` — all PASS except S3a (the `nobody` file-layer check: `ctl1` 2 lines, `ctl2` 4 lines — i2cp and ctl sockets of the cli and srv routers).
- **Reason:** in proot the kernel sees a single real uid for all stand processes, so Unix socket file permissions are not enforced at connect time — the check reaches the router's peer-uid layer (`closed_no_reply`) instead of `EACCES`. Confirmed by a micro-test independent of the stand: socket `0600` owned by uid 0, `runuser -u nobody connect()` -> `CONNECT_OK`.
- **Conclusion:** S3a is checked in CI only. On the GitHub runner it passes with `connect_err=EACCES` on every S3a line (verified in the run of record).

## Amendment — patch `0015`: start errors stop the router (local, 2026-12-11)

Criteria: [`f8-test-matrix.md`](f8-test-matrix.md), section "Amendment".
Evidence of record: the F-7 CI run of record [48783172815](https://github.com/kidulinim/inim/actions/runs/48783172815) (patches `0014` + `0015`): success, 25/25 modes, V1–V8 ok; test-i2cp-unix U7–U8 and f7-surface-check D1–D8 passed in both images (raw logs `runs/6a41ab3b296cbea584f3157e5f1556a8b0d6193a/e1/48783172815-1/`)

| Check | Regular | `-DINIM_TEST_HOOKS` |
|---|---|---|
| `test-i2cp-unix` (U1–U8) | all checks passed | all checks passed |
| 12 unit tests | 12/12 | 12/12 |
| `f7-surface-check.py`, rows D1–D8 included | 99 checks passed | 96 checks passed |
| e1 stand, 6 modes (`case1`, `ctl1`, `els1`, `ev1`, `f4allow`, `dg1`) | — | all PASS, each on the first stand start; no router log has an `INIM fork F-8` line |

Before the fix, on the `0001–0014` regular image: I2CP enabled without a path,
and a regular file at `i2cp.unixsocket`, each left the router running for 10 s
and more without I2CP (critical log line only). With `0015`: exit status 1
before NetDB (D1–D5), or right after the client context with a clean shutdown
(D6, D7); the regular file and the other process's socket untouched.

Mutations M8–M11 all killed: M8 → D1–D5 "stopped before NetDB" red; M9 → D6,
D7 red (the router keeps running); M10 → U7 red, and D2/D4 red (the router
would delete the regular file); M11 → U8 red, D4/D5 red.

The first mutation run hung in the checker, not the router: the "other
process" socket was held with a backlog of 1 and never accepted, and a blocking
`connect` to a full Unix socket waits forever. The checker now listens with a
backlog of 64 and connects with a 5 s timeout.

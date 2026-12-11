# F-7 results — strip unused surfaces

Design: [`f7-surfaces.md`](f7-surfaces.md). Criteria:
[`f7-test-matrix.md`](f7-test-matrix.md). Fork patch `0014` on `0001–0013`
(i2pd 2.61.0 `635b013a`).

## Evidence of record

CI [48783172815](https://github.com/kidulinim/inim/actions/runs/48783172815) (run of record) on commit `6a41ab3b296cbea584f3157e5f1556a8b0d6193a`, branch `l1/f7-surfaces`, merged to `main` unchanged: `success`, `build` 7 min / `e1` 116 min. **25/25 modes PASS, V1–V8 ok, 15 patches, 12 unit tests both images** — `test-stripped-surfaces: all checks passed (115 checks)` x2, `test-i2cp-unix: all checks passed` (U1–U8) x2, `OK: F-7 surfaces absent in regular build` and `OK: F-7 surfaces absent in INIM_TEST_HOOKS build (server tunnels present)`, `f7-surface-check (regular): all checks passed (99 checks)`, `f7-surface-check (hooks): all checks passed (96 checks)` (D1–D8 included). Raw logs `ci-evidence` branch, `runs/6a41ab3b296cbea584f3157e5f1556a8b0d6193a/e1/48783172815-1/`

## Local verification (2026-12-11)

Ubuntu 24.04, GCC 13.3, 2 cores; both images built from `make clean`; the
patch series applied with `git am` on a fresh checkout of the pinned commit
(14 patches) gives the same tree.

### Level 1 — unit tests

| Image | Result |
|---|---|
| regular | 12/12 `all checks passed`; `test-stripped-surfaces` 115 checks |
| `-DINIM_TEST_HOOKS` | 12/12 `all checks passed`; `test-stripped-surfaces` 115 checks |

`test-control` failed once in the first regular run (C7 race, coders-notes);
after the C7 fix 15/15 runs, and 25/25 with both cores saturated.

### Level 2 — build check

`OK: F-7 surfaces absent in regular build` and
`OK: F-7 surfaces absent in INIM_TEST_HOOKS build (server tunnels present)`;
every N1–N4 row OK. Regular debug image (`make`, default `DEBUG=yes`): 110 MB
on `0001–0013`, 73 MB with `0014`. A CMake release build is 5.4 MB and passes
the same symbol and surface checks; CMake `WITH_UPNP=ON` stops at configure.

### Level 3 — surface check (offline router)

| Image | Result |
|---|---|
| regular | 65 checks passed; listeners: NTCP2 port, `i2cp.sock`, `ctl.sock`, nothing else |
| `-DINIM_TEST_HOOKS` | 62 checks passed (3 runs) |
| both images with `0015` (rows D1–D8 of the F-8 amendment added to the same script) | 99 (regular) / 96 (test-hook) checks passed |
| `0001–0013` regular image (control, stock defaults) | fails A2, A3, A6, A7, A8 and every B row: TCP 4444, 4447, 7070, 7656 and UDP 7655 listening, `addressbook/` created, two local destinations at shutdown, no option refused |

The first test-hook run lost the F-7 log line in 3 of 8 refusals (stderr
had it every time): `Log::Run` did not drain its queue at stop. Fixed in
`0014`; L1 checks it.

### Mutations

| # | Mutation | Red |
|---|---|---|
| M1 | Daemon refusal disabled | surface check B |
| M2 | `sam.enabled` dropped from the list | unit P1; surface check B |
| M3 | `httpproxy.enabled` default true | unit C1; surface check A1 |
| M4 | Extra local destination at start | surface check A8 (`found 1`) |
| M5 | `Log::Run` drain removed | unit L1 (`0 of 20`); the surface check caught it in 1 of 3 runs |
| M6 | `TunnelsConfBuilt ()` true in regular builds | unit P6; surface check C1/C2 |
| M7 | `SAM.cpp` back in `filelist.mk` | build check N1 only — the binary and the runtime stay green (nothing references SAM, static linking drops it) |

All seven killed.

### Level 4 — stand (test-hook image with `0001–0014`)

| Mode | Result | Stand starts | Time |
|---|---|---|---|
| `case1` (E-1) | PASS | 1 | 159 s |
| `case4` (E-1, key removal on an established session) | PASS | 1 | 242 s |
| `f4allow` (F-4) | PASS | 1 | 165 s |
| `els1` (ADR-018) | PASS | 1 | 170 s |
| `ctl1` (F-8) | PASS | 1 | 154 s |
| `ev1` (F-5) | PASS | 1 | 199 s |
| `dg1` (F-9) | PASS | 1 | 281 s |

No router log of these modes has a proxy, SAM, web console, address book or
shared-destination line. The full set of 25 modes runs in CI.

### Found on the way

- F-8's refusals (I2CP enabled without a socket; a socket path that is not a
  socket) left the router running without that server: `ThrowFatal` is a
  no-op on Linux. Measured on the regular image
  ([f7-surfaces.md §4](f7-surfaces.md)); owner decision: they stop the router,
  patch `0015`.
- `ar -r` keeps archive members that left the file list: after M7 the
  restored tree still had `SAM.o` in `libi2pdclient.a` until the archive was
  deleted. CI builds from clean; noted in coders-notes and the fork README.

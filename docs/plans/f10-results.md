# F-10 results — embedded router (Android library) and reproducible builds

Design: [`f10-embedded-android.md`](f10-embedded-android.md). Criteria:
[`f10-test-matrix.md`](f10-test-matrix.md). Fork patch `0019` on `0001–0018`
(i2pd 2.61.0 `635b013a`).

## Evidence of record

CI run of record: [49121345409](https://github.com/kidulinim/inim/actions/runs/49121345409) on commit `e3f5b3f62aecb9fce806c2fb14870936eb193275`. Jobs: `build` 8 min,
`e1` 123 min (attempt 2: 27/27 PASS; attempt 1 was red on mode `e2` only — the
runner paused, all four stand routers silent at 16:07:07–08 and 16:07:12 UTC,
two in-flight LeaseSet lookups timed out (1.6 s), replies arrived 2–5 s later;
not related to `0019`; e1 attempt 2 is of record), `f10` 8 min, all green.
27/27 modes PASS, V1–V10 ok (`e1`: V1–V8; `f10`: V1–V6, V9, V10), `test-embed`
73 checks in both images. Evidence: `runs/e3f5b3f62aecb9fce806c2fb14870936eb193275/e1/49121345409-2/` and
`runs/e3f5b3f62aecb9fce806c2fb14870936eb193275/f10/49121345409-1/`. `libinim_i2pd.so` on CI = local cf3c1b40ef3144d08d9b7f69e2eddacebe260026a4ce05c009140b3d471977c5
(reproducible on another machine); Linux i2pd also equal (91bd221af013848c730bcca3dd859a8e9641d8b2273a1c68fec159d4b7aa8c55).

## Local verification (2026-12-13)

Ubuntu 24.04, GCC 13.3, GNU Make 4.3, 2 cores; Android NDK 29.0.14206865
(clang 21). The 19 patches applied with `git am` on a fresh checkout of the
pinned commit give the same tree as the working tree (tree `89cd8500`);
`git diff --check 635b013a..HEAD` clean.

The workflow's `build` and `f10` jobs were run step by step in fresh copies of
the repository (the steps' own scripts, the upstream fetched from a local
clone at the pinned commit, apt and the NDK download skipped; evidence with
`PUSH=0`, and the `f10` record once published into a local bare repository).

### Level 1 — unit tests, `build` job steps

| Image | Result |
|---|---|
| regular | 15/15 unit tests pass; `test-embed: all checks passed (73 checks)`; `test-stripped-surfaces` 115; `test-transit` 210; `f7-surface-check (regular)` 99 |
| `-DINIM_TEST_HOOKS` | 15/15 unit tests pass; `test-embed: all checks passed (73 checks)`; `test-stripped-surfaces` 115; `f7-surface-check (hooks)` 96 |

`ci-evidence.sh` on that log: V1 19/19, V2 (with `embed in both images`), V3,
V4 19/19, V5 (with `InimEmbed.cpp` and `Config.cpp`), V6 — all ok; overall
success.

`test-embed` takes about 3 s: one router start (8 ms) and stop (2 ms) in the
test's process, four child processes for the refusals, and three 1 s waits in
E3 and E4 on purpose (the I2CP thread must be idle before a connection).

### Stand modes (regression, `e1` job steps)

`0019` changes the base class of the I2CP server every stand mode uses. With
the test-hook binary of the build above: `e1-selftest.sh` ALL PASS (156), and
six modes that use I2CP over the Unix socket, the control channel or both —
`case1`, `ctl1`, `els1`, `dg1`, `lsq1`, `tr1` — each RC=0 with its markers and
`OK(V7)=1`, 20 min in all. The other 21 modes run in CI.

### Mutations

Each mutation was built into the libraries and `test-embed` (regular image)
and run; the result names the row that failed (the one after the last row the
test printed) and its assertion.

| # | Mutation | Result |
|---|---|---|
| M1 | `I2CPServer` without work guard | killed in E3 (`GetDateExchange (first)`: the first I2CP connection gets no SetDate) |
| M2 | `ParseCmdline` exits again in embedded mode | killed in N1 (the child exits instead of returning -1) |
| M3 | `Stop` cancels the closed acceptor | killed in E7 (the I2CP connections are not closed after `stop`) |
| M4 | `--i2cp.unixsocket` no longer refused | killed in N3 (the error does not name the option) |
| M5 | no control-channel exclusion in `LocalServersStartError` | killed in N6 |
| M6 | socketpair without `SOCK_CLOEXEC` | killed in E3 (`FD_CLOEXEC` not set) |
| M7 | `inim.control.embedded` not set by the API | killed in N6: with the option off, `inim.control.unixsocket` in `i2pd.conf` is no longer an error. Run again with N6 skipped: killed in E4 (`ctl >= 0`: no control channel to connect to) |
| M8 | `ParseConfig` exits again in embedded mode | killed in N5 |

M6 was added and M7's expected row extended (N6 first, E4 with N6 skipped)
in this run, before any CI run; the criteria rows themselves are unchanged.

After the mutations the restored tree passes `test-embed` again.

### Level 2 — the Android library (`build-android.sh`)

Build A of the `f10` job steps (`<work>/android-a`), NDK at its own path:

```
OK: NDK 29.0.14206865
OK: openssl-3.5.10.tar.gz sha256 809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03
OK: boost_1_89_0.tar.gz sha256 9de758db755e8330a01d995b0a24d09798048400ac25c03fc5ea9be364b13c93
OK: OpenSSL 3.5.10 static libraries
OK: Boost 1.89.0 program_options
OK: i2pd libraries (libi2pdembed.a: InimEmbed.o, Daemon.o; no UnixDaemon.o)
OK: AArch64 ELF shared library
OK: SONAME libinim_i2pd.so, NEEDED only system libraries: libc.so libdl.so liblog.so libm.so libz.so
OK: no TEXTREL
OK: exported symbols are the 8 inim_router_* functions only
OK: LOAD segments aligned to 16 KB
OK: no build, NDK, tree or home path in the library
OK: libinim_i2pd.so arm64-v8a sha256 cf3c1b40ef3144d08d9b7f69e2eddacebe260026a4ce05c009140b3d471977c5
```

| | |
|---|---|
| A1–A8 | all OK |
| `libinim_i2pd.so` | 9.5 MB stripped; SHA-256 `cf3c1b40ef3144d08d9b7f69e2eddacebe260026a4ce05c009140b3d471977c5` |
| `InimEmbed.h` | SHA-256 `38881392ecc2ad9951cc28eb79b26ad70c0fcaef8929372ff8f46c96680bd183` |
| Time | 4–5 min on 2 cores (archives from the cache); a Linux build of the check takes about 6 min |

The `OK: NDK`, `OK: AArch64 ELF shared library` and `OK: no TEXTREL` lines
were added after the first local runs: the checks were there and failed closed
(no final marker), but the matrix asks for one `OK:` line per check. The
library's hash is the same before and after (only `echo` lines changed).

### Level 3 — reproducible builds (`f10-repro-check.sh`)

Three runs, each from scratch, in different directories: the standalone
check from the working tree (Linux and Android separately) and the `f10` job
steps (all). Every pair identical:

| # | Artifact | SHA-256 (A = B) |
|---|---|---|
| R1 | Linux `i2pd` (with `.debug_info`) | `91bd221af013848c730bcca3dd859a8e9641d8b2273a1c68fec159d4b7aa8c55` |
| R1 | `libi2pd.a` | `c06a5a57b984fe635f4bcb27d78eba8af90da85a99dfae32dc0e0576d27a13f4` |
| R1 | `libi2pdclient.a` | `d0ea4b274b5a8558c505f0e3a4c171a5056410d5a7d150d444f47d4586757370` |
| R1 | `libi2pdlang.a` | `92db3e4e76d51368779f4183772f8cbeddc21c9e33f1b9488daeac882006993c` |
| R1 | `libi2pdembed.a` | `812613f2d81628aaed9c571c50e2914212464058dc276f4fc7ebc028542a37dd` |
| R2 | `libinim_i2pd.so` stripped | `cf3c1b40ef3144d08d9b7f69e2eddacebe260026a4ce05c009140b3d471977c5` |
| R2 | `libinim_i2pd.so` before strip | `111720df080dd80365dcec37d7f54b8450b8276334b9d6a4ab3cdb6beb6f1fb3` |
| R3 | build directories, NDK path | absent in both |

The hashes are also equal across the three runs, so the result does not depend
on the directory the job runs in. The Linux hashes hold for this machine's
compiler and Ubuntu's Boost and OpenSSL packages; another machine with other
package versions builds another `i2pd`, which is why R1 compares two builds
of one job. The Android library uses no system package: every input is pinned.

Why the prefix map matters: `Log.cpp` compiled in two directories without
`-ffile-prefix-map` gives two different objects (`d2b3fcc2…`, `8b78b8d5…`, the
directory is in the debug info); with it both are `5ced95c1…`.

### The `f10` job and V9/V10

The `f10` job's steps, run as written (NDK from a local install, archives
from the cache): `f10-repro-check.sh … all` ends with
`OK: F-10 reproducibility check (all)`; `ci-evidence.sh` with `JOB_NAME=f10`,
`F10_EXPECTED=1` and the `build` job's log gives V1–V6 ok, V9 ok, V10 ok,
overall success, the row `f10:success` with `V7=skipped V8=skipped V9=ok
V10=ok`, and publishes `result.txt`, `f10.log` (370 KB), `patches.sha256`
and `libinim_i2pd.SHA256SUMS` to `runs/<sha>/f10/<run id>-<attempt>/`
(tested with a local bare repository). The job took about 26 min.

Fail-closed checks of the validators (same logs, one thing broken at a time):

| Change to the log | Result |
|---|---|
| `test-embed: all checks passed` only once in `build.log` | V2 FAIL, overall invalid |
| no compile line for `InimEmbed.cpp` | V5 FAIL, overall invalid |
| no `OK: F-10 reproducibility check (all)` | V10 FAIL, overall invalid |
| a line `FAIL: …` added | V10 FAIL, overall invalid |
| no `exported symbols …` line | V9 FAIL, overall invalid |
| no `f10.log` | V9 and V10 FAIL, overall invalid |
| logs restored | V9, V10 ok, overall success |

## Found on the way

- **An adopt-only I2CP server never served.** Without a listener the
  `I2CPServer`'s `io_context` had no work: `run ()` returned at once, the
  service loop called it again on a stopped context, and handlers posted for
  an adopted socket never ran. Fixed in `0019` (`RunnableServiceWithWork`);
  mutation M1 shows E3 catches it. The upstream listener mode never hit it: a
  pending `accept` is work.
- **Option and config errors ended the process.** `Config.cpp` calls
  `exit ()` on a parse error, `--help` and `--version`; `ThrowFatal` is
  `noexcept`. For a library inside the app that is a crash of the app. Fixed in
  `0019`: in embedded mode `i2p::config` throws `ParseError`, the API returns
  -1 with the message (N1, N2, N5; mutations M2, M8).
- **Boost 1.89 no longer pulls `deadline_timer` in through other asio
  headers.** `InimControl.h` failed to compile with the Android build's Boost;
  `0019` includes `<boost/asio/deadline_timer.hpp>` explicitly (Ubuntu's Boost
  1.83 is unaffected).
- **`--exclude-libs,ALL` hid the API.** The API lives in an archive, so the
  linker option made the library export nothing; the version script alone
  decides what is exported (A4).
- **OpenSSL's `Configure` for `android-arm64` wants the NDK clang first in
  `PATH`**; the script gives OpenSSL's build its own `PATH`.
- **SIGPIPE in the workflow's version lines.** `make --version | head -1`
  under `set -o pipefail` failed once locally with status 141 (`head` exits
  before `make` has written everything; it depends on timing, so CI never
  showed it). The `build` job's and the new `f10` job's version lines now use
  `sed -n 1p`, which reads all its input.

## Not covered

- The library on an Android device or emulator: E-8 (the app loads it).
- A second machine building the same library: the release-time check (design
  §5). The first CI run gives a first data point: its `libinim_i2pd.so`
  SHA-256 compared with the local `cf3c1b40…` is recorded under Evidence of
  record (not a criterion).
- Windows: not planned yet.

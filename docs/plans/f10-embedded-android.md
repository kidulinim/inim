# F-10 — Embedded router (Android library) and reproducible builds

Spec v0.11: Appendix A F-10 ("Reproducible builds, Android JNI library target,
pinned upstream base, patch series kept rebased"), §3 (the router is an embedded
library on Android; I2CP over a Unix socket or an in-process pipe, never an open
TCP port; frontends never talk to i2pd, only the core does), §10.1 (Android:
core embedded in-process, i2pd fork embedded as a native library; GitHub
Releases with reproducible builds so anyone can verify an APK against the
source), ADR-008. Register: AC-P1-F10. Fork patch `0019`, scripts
`i2pd-fork/scripts/build-android.sh` and `f10-repro-check.sh`, CI job `f10`.
Criteria: [`f10-test-matrix.md`](f10-test-matrix.md); results:
[`f10-results.md`](f10-results.md).

The pinned base and the maintained series of F-10 were done earlier (AC-P0-03,
`UPSTREAM.md`, CI). This step adds the other two parts: the library the Android
app embeds, and builds that come out byte-identical.

## 1. What the fork had

- **Sockets for an embedding app existed, a mode for them did not.** Patch
  `0008` gave `I2CPServer::AdoptSocket (fd)` and
  `InimControlServer::AdoptSocket (fd)`, and the control server already runs
  with an empty path (adopted sockets only). But `ClientContext` starts I2CP
  only with `i2cp.unixsocket` or `i2cp.tcp`, and the control channel only with
  `inim.control.unixsocket`; patch `0015` stops the router when I2CP is enabled
  without either (ADR-008: "an embedded router that gets I2CP only through
  `AdoptSocket` needs an explicit mode for that").
- **An adopt-only I2CP server would not serve.** `I2CPServer` was a plain
  `RunnableService`: with no pending accept its `io_context` runs out of work,
  `run ()` returns, the loop spins and posted handlers never run. The control
  server had the same problem and got a work guard in `0008` (found by
  `test-control`). Confirmed for I2CP by a probe: an adopted connection 300 ms
  after `Start ()` got no answer.
- **Option errors end the process.** `i2p::config::ParseCmdline` and
  `ParseConfig` print and call `exit ()` on a bad option, a missing config
  file, `--help` and `--version`. `ThrowFatal` before them is `noexcept` and
  cannot carry an exception out. In an app, a bad option would kill the app.
- **No library target.** The Makefile builds `libi2pd.a`, `libi2pdclient.a`,
  `libi2pdlang.a` and the binary; the daemon logic (`Daemon_Singleton::init`,
  `::start` with the F-7 refusal and the F-8 start checks) lives in
  `daemon/Daemon.cpp`, linked only into the binary.
- **The build directory is in the objects.** With the default `-g`, the debug
  info records the compilation directory; Boost.Asio error locations use
  `__FILE__`. A build in another directory gives another binary.

## 2. Decisions

1. **A C API, not JNI glue.** The spec says "Android JNI library target". On
   Android the INIM core (Rust, loaded through UniFFI) owns the router, and the
   hard rule of spec §3 forbids frontends to talk to it. The only caller is the
   core, which calls C functions directly over Rust FFI; Kotlin never calls the
   router, so JNI bindings would be dead code that invites exactly the forbidden
   access. The library is therefore an NDK shared library with a C API
   (`daemon/InimEmbed.h`), loaded into the same app as the core. A C boundary
   also lets the library carry its own static C++ runtime next to the core's.
   If a Kotlin entry point is ever needed, it is a few lines on top of this API.
   *This reads "JNI library target" as "native library in the Android app";
   ADR-008 records it.*
2. **Two options, one per server**, like the existing pairs:
   `i2cp.embedded` and `inim.control.embedded` (default false). Embedded
   excludes a path and TCP for I2CP, and a path for the control channel;
   the pre-NetDB check of `0015` refuses the combinations.
3. **Daemon_Singleton, not `api.cpp`.** Upstream's `libi2pd/api.cpp` starts
   NetDB, transports and tunnels without the client context, and without the
   fork's checks. The embedded router goes through `Daemon_Singleton::init` and
   `::start`, the path of the binary, in a subclass without the platform parts
   (fork, pid file, signal handlers, rlimits).
4. **One router per process, started once.** i2pd keeps its configuration
   (`config::Init` may run once) and its subsystems in process-wide state.
   After `inim_router_stop ()`, or a start that failed after touching that
   state, a new router needs a new process (on Android: the core's service
   process). Checks that do not touch i2pd (datadir, refused options) may be
   corrected and retried.
5. **No exit in embedded mode.** `i2p::config::SetEmbedded (true)` turns the
   `exit ()` paths of `ParseCmdline` / `ParseConfig` into a `ParseError`
   exception, also for `--help` and `--version`. The binary is unchanged.

## 3. The embedded router (patch `0019`)

### C API — `daemon/InimEmbed.h`, `daemon/InimEmbed.cpp`

| Function | Behaviour |
|---|---|
| `inim_router_api_version ()` | `INIM_EMBED_API_VERSION` (1) |
| `inim_router_version ()` | i2pd version, `"3.0.0"` (3.0.0.1 names itself so) |
| `inim_router_start (datadir, argc, argv, err, errlen)` | 0 when the router runs; -1 and a reason in `err`. `datadir` must exist (router state, `certificates/` unless `--certsdir`; an `i2pd.conf` in it is read). `argv` are options as on the command line, without a program name. Sets `i2cp.enabled`, `i2cp.embedded`, `inim.control.embedded`; refuses those and `--datadir`, `--daemon`, `--service`, `--i2cp.unixsocket`, `--i2cp.tcp`, `--inim.control.unixsocket`, `--help`, `-h`, `--version` |
| `inim_router_i2cp_connect ()` / `inim_router_control_connect ()` | `socketpair (AF_UNIX, SOCK_STREAM \| SOCK_CLOEXEC)`; one end to `AdoptSocket`, the other returned (the caller closes it to end the connection); -1 when not running |
| `inim_router_set_online (online)` | `Transports::SetOnline` (Android: the ConnectivityManager's view) |
| `inim_router_is_running ()` | 1 between a successful start and stop |
| `inim_router_stop ()` | stops the router; every I2CP and control connection is closed (the caller's ends read EOF); returns when the threads have stopped |

All calls are serialized by one mutex; no C++ exception crosses the API. The
peer check of `0008` (`SO_PEERCRED` uid) holds for adopted sockets too: a
socketpair in the same process has the same uid. A write after the router closed
its end raises `SIGPIPE` unless the caller writes with `MSG_NOSIGNAL` or ignores
the signal (Android's runtime ignores it). Logging comes from the options
(`--log=file --logfile=...`); without them i2pd logs to stdout, which on
Android goes nowhere.

The API is in `libi2pdembed.a` (`InimEmbed.o`, `Daemon.o`; on Linux also
`UnixDaemon.o`, which the `Daemon` macro in `Daemon.cpp` needs; Android builds
with `-DANDROID` and Daemon.h's own dummy). `InimEmbed.cpp` is filtered out of
the binary's sources.

### Router side

- `i2cp.embedded`: `I2CPServer (bool isSingleThread)` — no listener, the
  acceptor stays closed; `Start` and `Stop` skip it (`cancel ()` throws on a
  closed acceptor). `I2CPServer` is now a `RunnableServiceWithWork` in every
  mode (with a pending accept the guard changes nothing; `StopIOService` stops
  the `io_context` with or without it).
- `inim.control.embedded`: `InimControlServer ("", resolver)`.
- `I2CPListenPolicyError (enabled, path, tcp, embedded)` and
  `LocalServersStartError (…, i2cpEmbedded, controlEmbedded)`: the
  combinations with a path or TCP are refused before NetDB, and recorded by
  `ClientContext` if they get that far.
- `ClientContext::GetI2CPServer ()` (non-const) and `GetInimControl ()` for
  `AdoptSocket`.
- `libi2pd_client/InimControl.h` includes `boost/asio/deadline_timer.hpp`:
  Boost 1.89 (the Android build) no longer pulls it in through `asio.hpp`.

## 4. The Android library — `build-android.sh`

Run from the patched tree with `ANDROID_NDK_HOME` set; the output is
`<out>/arm64-v8a/libinim_i2pd.so` (stripped), `InimEmbed.h`, `SHA256SUMS`.

| Pinned | Value | Why / source of the checksum |
|---|---|---|
| NDK | 29.0.14206865 (refused otherwise) | the compiler is part of what is reproduced |
| API level | 26 | spec §4: Android minSdk 26 |
| ABI | arm64-v8a | 64-bit ARM phones; x86_64 (emulators) can be added as a second ABI |
| OpenSSL | 3.5.10 (LTS line), SHA-256 `809c7302…ca03` | release of 1 Dec 2026; the checksum agrees at github.com/openssl and openssl.org |
| Boost | 1.89.0, SHA-256 `9de758db…3c93` | as archives.boost.io publishes it; program_options compiled, the rest header-only |

Steps: OpenSSL (`Configure android-arm64 --prefix=/ no-shared no-tests no-docs
no-apps no-filenames`, built in its own tree, installed with `DESTDIR`); Boost
program_options from source with `llvm-ar rcsD`; the i2pd libraries with the
fork's own Makefile on a copy of the tracked files (so the file lists are those
of the Linux build); `libinim_i2pd.so` linked with `--whole-archive
libi2pdembed.a`, a version script that exports only the eight `inim_router_*`
functions, `-static-libstdc++`, `--gc-sections`, 16 KB page alignment
(`max-page-size=16384`, required for devices with 16 KB pages), build ID.

Checks (each prints an `OK:` line, any failure stops the script): AArch64 ELF;
SONAME `libinim_i2pd.so`; NEEDED only `libc`, `libm`, `libdl`, `liblog`,
`libz`; exactly the eight exported functions; no TEXTREL; LOAD segments
aligned to 0x4000; no build, NDK (given or real path), tree or home path in the
file; `libi2pdembed.a` without `UnixDaemon.o`.

Practical notes for the build (also in `coders-notes.md`): OpenSSL's Configure
wants the NDK's own `clang` first in `PATH`; the fork's `Makefile.linux`
recognizes clang only by a `CXX` that starts with `clang`, so the script puts
`clang`/`clang++` wrappers (with `--target=aarch64-linux-android26`) first for
the i2pd part; `--exclude-libs,ALL` must not be used (it hides the API, which
is in an archive) — the version script makes everything else local.

## 5. Reproducible builds

What makes the output independent of the build:

- every i2pd object gets `-ffile-prefix-map=$(CURDIR)=.` (Makefile, patch
  `0019`); the Android build adds maps for its work directory and the NDK (the
  given and the real path);
- archives are deterministic (`llvm-ar D`; GNU ar on Ubuntu writes
  deterministic archives by default);
- OpenSSL: prefix `/` with `DESTDIR` (no build path in `OPENSSLDIR` and
  friends), `no-filenames`, `SOURCE_DATE_EPOCH` = its release date from
  `VERSION.dat` for the "built on" string;
- `LC_ALL=C`, `TZ=UTC`, `umask 022` inside `build-android.sh`; sorted file
  lists.

What is verified (`f10-repro-check.sh`, CI job `f10`): each target is built
twice from scratch — build A in `<work>/a`, `TZ=UTC`, `LC_ALL=C`, `umask 022`,
all jobs, the NDK at its path; build B later, in a longer path,
`TZ=Pacific/Kiritimati`, `LC_ALL=C.UTF-8`, `umask 077`, one job less, the NDK
through a symlink elsewhere — and the results are compared byte for byte: the
Linux `i2pd` (regular build, debug info included) and its four archives, the
Android library stripped and unstripped. Neither build directory may appear in
the results.

What is not verified here: a build on another machine or distribution. For the
Android library that is the point of pinning the NDK (it carries its own
compiler, linker and sysroot); for the Linux binary the toolchain is the
distribution's (Ubuntu 24.04, gcc 13.3 in CI), so a Linux binary is
reproducible given that toolchain. A release build is checked against an
independent rebuild when releases begin (spec §10.1, release-key custody (6)).

## 6. Out of scope

- Running the library on Android (device or emulator): with E-8, which needs
  this target and real devices anyway. The C API's behaviour is verified on
  Linux with the same code (`test-embed`); the Android build is verified as a
  build (A1–A8).
- APK packaging, signing, the core's FFI binding: Phase 2/7.
- Windows named pipes (`f8-control-channel.md` mentions them "later in F-10"):
  no Windows target is planned yet; a separate decision.
- A second ABI (x86_64) and an Android logcat sink for the router log.

## 7. Upstream

Not upstream candidates: the embedded modes, the API and the work guard serve
the fork's adopt-only servers. The explicit `deadline_timer.hpp` include is
needed only by the fork's own `InimControl.h`. The reproducibility map in the
Makefile would be a small upstream change, noted in `UPSTREAM.md`.

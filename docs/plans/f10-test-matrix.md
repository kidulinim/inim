# F-10 test matrix — embedded router (Android library) and reproducible builds

Design: [`f10-embedded-android.md`](f10-embedded-android.md). Criteria are fixed
before the first CI run and not revised after it (a change after a run only by
the owner's decision, with the reason in the register).

**AC-P1-F10 is COMPLETE when** one CI run of record on the commit in `main` has
V1–V10 ok — V2 including `test-embed: all checks passed` in both images, V9 and
V10 from the `f10` job — every row below OK, and all 27 stand modes PASS with
their criteria unchanged (patch `0019` changes the I2CP server's base class,
which every stand mode uses).

## Level 1 — unit test `tests/test-embed` (regular and test-hook images)

A real router in the test's process, offline (netid 77, reseed off, NTCP2 on
127.0.0.1 only, SSU2 off), through the C API only. Refusals that must not end
the process run in child processes; a child that called `exit ()` shows a
status other than the expected one.

| # | Check |
|---|---|
| E0 | `inim_router_api_version ()` = 1, `inim_router_version ()` = the i2pd version of the base: `"3.0.0"` since 2026-12-24 (`"2.61.0"` before) |
| N7 | Before a start: `is_running` 0; `i2cp_connect` and `control_connect` return -1; `set_online` and `stop` do nothing |
| N3 | Each of `--i2cp.unixsocket`, `--i2cp.tcp`, `--inim.control.unixsocket`, `--i2cp.enabled`, `--i2cp.embedded`, `--inim.control.embedded`, `--datadir`, `--daemon`, `--service`, `--help`, `-h`, `--version`, `-version` → -1, the message names the option and says "refused"; i2pd state untouched (the process starts a router later) |
| N4 | datadir absent, empty, or a regular file → -1 "not an existing directory" |
| N1 | Child: an unknown option → -1 with "Error while parsing arguments", the process lives on; a second start in it → -1 "new process"; `is_running` 0 |
| N2 | Child: `i2p::config` in embedded mode, `ParseCmdline` with `--help`, then `--version` → `ParseError` "not available", no exit |
| N5 | Child: `i2pd.conf` in the datadir with an unknown option → -1 with "Error while parsing config file", the process lives on |
| N6 | Child: `i2pd.conf` sets `i2cp.unixsocket` and `inim.control.unixsocket` → -1 naming both exclusions ("i2cp.embedded excludes i2cp.unixsocket and i2cp.tcp", "inim.control.embedded excludes inim.control.unixsocket"); no socket file at either path; the router log has no "Starting NetDB" |
| E1 | Start with the offline config → 0; `is_running` 1 |
| E2 | A second start while running → -1 "already running" |
| E3 | 1 s after the start, an I2CP connection: close-on-exec, GetDate → SetDate; closed; 1 s later (the I2CP thread idle again) two more connections, GetDate → SetDate on each |
| E4 | 1 s later, a control connection: `hello` answered with `impl` `i2pd-inim`; `transit.get` (id 7) → `res`, id 7, `ok` true |
| E5 | The process's listening TCP sockets (`/proc/net/tcp`, `tcp6`, by inode) are exactly the NTCP2 port; no Unix socket of the process is bound to a name; no `i2cp.sock` / `ctl.sock` in the datadir |
| E6 | `set_online (0)` → `Transports::IsOnline ()` false; `set_online (1)` → true |
| E7 | `stop` returns in < 30 s; `is_running` 0; the two I2CP and the control connection read EOF with no data; no thread of the router is left (since patch `0041`); connects → -1; a new start → -1 "new process"; a second `stop` does nothing |
| E8 | The router log has "I2CP: embedded, no listener; adopted sockets only", "Starting INIM control channel, embedded (adopted sockets only)", "InimEmbed: router running, embedded (INIM fork F-10)", and no "listening on unix socket" |

Last line: `test-embed: all checks passed (74 checks)`.

### Mutations (local, before the first CI run; each must fail `test-embed`)

| # | Mutation | Expected to fail |
|---|---|---|
| M1 | `I2CPServer` back to a plain `RunnableService` (no work guard) | E3 |
| M2 | `ParseCmdline` in embedded mode calls `exit ()` again (no `ParseError`) | N1 |
| M3 | `I2CPServer::Stop` cancels the closed acceptor | E7 |
| M4 | The API no longer refuses `--i2cp.unixsocket` | N3 |
| M5 | `LocalServersStartError` without the control-channel exclusion | N6 |
| M6 | The connection pair without close-on-exec (`SOCK_CLOEXEC` dropped) | E3 |
| M7 | `inim_router_start` does not set `inim.control.embedded` | N6 (the control channel's exclusion is then not checked); with N6 skipped, E4 |
| M8 | `ParseConfig` in embedded mode calls `exit ()` again | N5 |

## Level 2 — the Android library (`build-android.sh`, CI job `f10`, V9)

| # | Check (each an `OK:` line in `f10.log`) |
|---|---|
| A1 | OpenSSL 3.5.10 and Boost 1.89.0 archives match their pinned SHA-256; NDK 29.0.14206865 (any other revision refused) |
| A2 | `libinim_i2pd.so` is an AArch64 ELF shared library |
| A3 | SONAME `libinim_i2pd.so`; NEEDED only `libc.so`, `libm.so`, `libdl.so`, `liblog.so`, `libz.so` (no `libc++_shared.so`) |
| A4 | The dynamic symbol table defines exactly the eight `inim_router_*` functions |
| A5 | Every LOAD segment is aligned to 16 KB (0x4000) |
| A6 | No TEXTREL |
| A7 | No build directory, NDK path (given or real), tree path or home path in the file |
| A8 | `libi2pdembed.a` of the Android build holds `InimEmbed.o` and `Daemon.o`, not `UnixDaemon.o` |

## Level 3 — reproducible builds (`f10-repro-check.sh`, CI job `f10`, V10)

Build A: `<work>/a`, `TZ=UTC`, `LC_ALL=C`, `umask 022`, all jobs, the NDK at its
path. Build B, after A: a longer path, `TZ=Pacific/Kiritimati`, `LC_ALL=C.UTF-8`,
`umask 077`, one job less (Linux), the NDK through a symlink elsewhere. Both from
scratch, from the tracked files of the patched tree.

| # | Check |
|---|---|
| R1 | Linux, regular build with its default flags (debug info included): `i2pd`, `libi2pd.a`, `libi2pdclient.a`, `libi2pdlang.a`, `libi2pdembed.a` identical in A and B; the binary has `.debug_info` |
| R2 | Android: `libinim_i2pd.so` identical in A and B, stripped and before stripping |
| R3 | Neither build directory (and for Android no NDK path) appears in the results |

Markers: `OK: F-10 reproducible: Linux i2pd <sha256>`, `OK: F-10 reproducible:
libinim_i2pd.so arm64-v8a <sha256>`, both R3 lines, `OK: F-10 reproducibility
check (all)`; no line starting with `FAIL` in `f10.log`.

## Validators (ci-evidence.sh)

- V2: `test-embed: all checks passed` at least twice (both images).
- V5: compile lines for `InimEmbed.cpp` and `Config.cpp`.
- V9 (job `f10`): the A1–A8 markers above (eleven `OK:` lines: NDK, both archives, the i2pd libraries, ELF type, SONAME and NEEDED, TEXTREL, exports, alignment, paths, the SHA-256 line).
- V10 (job `f10`): the R1–R3 markers, no `FAIL` line.
- V9 and V10 are skipped in the other jobs and fail closed in `f10`
  (`F10_EXPECTED=1`): a missing `f10.log` or marker makes the record invalid.

## Not covered (stated, not hidden)

- The library on an Android device or emulator: E-8.
- A build on another machine: the release-time check (design §5).
- Windows: not planned yet.

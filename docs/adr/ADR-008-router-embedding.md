# ADR-008: Router embedding, I2CP access control, Android service type

Status: draft (Phase 0) — decide before Phase 7; I2CP shape needed in Phase 1

## Context
Other Android apps must not reach I2CP (it has no authentication). Frontends never talk to i2pd; only the core does (spec 3).

## Decisions (to confirm)
- i2pd fork embedded as a native library on Android (JNI); child process on desktop/headless.
- I2CP over Unix socket or in-process pipe. No open TCP listener by default (fork F-8).
  **Implemented (fork patch `0008`, 2026-12-07):** `i2cp.unixsocket = <path>`
  (file mode `0600`, peer uid via `SO_PEERCRED` must equal the router's
  effective uid; no TCP listener then); `i2cp.tcp` (default **false**) is the
  only way to get the TCP listener, and `i2cp.enabled` without either stops the
  router; `I2CPServer::AdoptSocket (fd)` takes one end of a `socketpair` from
  the embedding app (Android, F-10). Abstract sockets are never used (no file
  permissions). The INIM control channel (`inim.control.unixsocket` or
  `InimControlServer::AdoptSocket`) carries the core's run-time commands for
  F-1 and F-4 in length-prefixed CBOR (ADR-003 profile).
  **Amended 2026-12-11 (owner decision; fork patch `0015`):** a start error of
  I2CP or the control channel stops the router (exit status 1, one line on
  stderr and in the log). Before patch `0015` these errors were reported only
  with `ThrowFatal`, which does nothing on Linux, so the router kept running
  without that server ([f7-surfaces.md §4](../plans/f7-surfaces.md)). Why:
  without the control channel the core cannot deliver key revocations (F-1)
  or receive events (F-5); without I2CP the router serves nobody yet keeps
  building tunnels and carrying transit; a socket another process answers on
  means a second router or a squatter. The listen policy and both socket paths
  are checked before NetDB; an error found only when the servers start (a
  missing directory, an I2CP TCP port in use) stops the router right after
  the client context. A stale socket is still replaced. Note for F-10: an
  embedded router that gets I2CP only through `AdoptSocket` needs an explicit
  mode for that; `i2cp.enabled` without a path or `i2cp.tcp` is refused.
- **F-8 thread rule:** the control channel runs on its own thread, but `m_ECIESx25519Sessions` / `m_ECIESx25519Tags` and the revoke path are owned by the destination's `io_context` thread. Any control command that mutates them (key-ring add/remove, session revoke, LeaseSet cache eviction) MUST be dispatched with `m_Service.post(...)` into the destination's thread — the channel thread must never touch those maps directly. This also closes the window where a LeaseSet decrypted before key removal could land in the cache after `RemoveKeyRingKey` returns. Documented in `libi2pd/Destination.h` (F-1 key ring section) and `ADR-019`. **Implemented in F-8:** `InimControlSession` resolves the destination (tunnels.conf destinations under `ClientContext`'s mutex, I2CP sessions in the I2CP thread), posts the operation into `dest->GetService ()`, and posts the result back to the control thread.
- **Implemented for F-10 (fork patch `0019`, 2026-12-13; verified by run 49121345409):**
  `i2cp.embedded` (I2CP without a listener, adopted sockets only) and
  `inim.control.embedded`, the explicit mode the note above asked for; both exclude a
  socket path (and I2CP also TCP). The library is a C API (`daemon/InimEmbed.h`:
  `inim_router_start`, `inim_router_i2cp_connect`, `inim_router_control_connect`,
  `inim_router_set_online`, `inim_router_stop`), built for Android as
  `libinim_i2pd.so` (arm64-v8a, API 26, NDK 29.0.14206865, only the C API exported).
  "JNI" is read as "native library in the app": the caller is the core (Rust, over
  FFI), never Kotlin (spec 3: frontends never talk to i2pd), so there are no JNI
  bindings. One router per process, started once; option errors are returned, never
  `exit ()`. Design: [f10-embedded-android.md](../plans/f10-embedded-android.md).
- **Implemented for desktop and headless (Phase 4 WP5a, 2026-12-20):** `inimd --router PATH`
  runs the fork's router as its child once the profile is initialized, with a configuration it
  writes at every start (`<profile>/router/i2pd.conf`: I2CP and the control channel on
  `router/i2cp.sock` and `router/ctl.sock`, the F-7 options off, `reseed.verify = true` with the
  router's certificates), in its own process group with an empty environment; ready when the
  control channel answers, checked every 30 s, restarted after 1 … 60 s, stopped with SIGTERM
  (SIGKILL after 10 s) when `inimd` stops; a router left by a killed `inimd` is stopped by the
  next one (pid file and command line). Design: [p4-router.md](../plans/p4-router.md); rows RU1 …
  RU5, RD1 … RD9 ([p4-test-matrix.md](../plans/p4-test-matrix.md) WP5).
- No externally reachable I2CP port; no dependency on a separate i2pd app.
- Android foreground-service type: evaluate `specialUse` + battery-optimization exemption in sideloaded builds; Play policy review does not apply. Android 15 limits `dataSync` foreground services in time [TV].
- Updates: releases as signed artifacts through GitHub (manual download); later over I2P with signed release manifest verified against pinned release key (ADR-008 in spec 10.1). The app never contacts GitHub or any clearnet host itself.

## Verification
Traffic audit E-9: the only non-router-link traffic the fork may originate is INIM's (router link layer and reseed excepted, per spec 1).

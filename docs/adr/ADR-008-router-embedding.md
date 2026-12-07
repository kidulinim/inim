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
- **F-8 thread rule:** the control channel runs on its own thread, but `m_ECIESx25519Sessions` / `m_ECIESx25519Tags` and the revoke path are owned by the destination's `io_context` thread. Any control command that mutates them (key-ring add/remove, session revoke, LeaseSet cache eviction) MUST be dispatched with `m_Service.post(...)` into the destination's thread — the channel thread must never touch those maps directly. This also closes the window where a LeaseSet decrypted before key removal could land in the cache after `RemoveKeyRingKey` returns. Documented in `libi2pd/Destination.h` (F-1 key ring section) and `ADR-019`. **Implemented in F-8:** `InimControlSession` resolves the destination (tunnels.conf destinations under `ClientContext`'s mutex, I2CP sessions in the I2CP thread), posts the operation into `dest->GetService ()`, and posts the result back to the control thread.
- No externally reachable I2CP port; no dependency on a separate i2pd app.
- Android foreground-service type: evaluate `specialUse` + battery-optimization exemption in sideloaded builds; Play policy review does not apply. Android 15 limits `dataSync` foreground services in time [TV].
- Updates: releases as signed artifacts through GitHub (manual download); later over I2P with signed release manifest verified against pinned release key (ADR-008 in spec 10.1). The app never contacts GitHub or any clearnet host itself.

## Verification
Traffic audit E-9: the only non-router-link traffic the fork may originate is INIM's (router link layer and reseed excepted, per spec 1).

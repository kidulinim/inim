# F-8 test matrix — I2CP and the control channel over local sockets

Criteria are fixed before the first run and not revised after it. U6, the
two-layer form of S3 and the session-B detail of `ctl2` 4 were written on
2026-12-07 together with the code that checks them, before the first unit
and stand runs.

- **Design:** [`f8-control-channel.md`](f8-control-channel.md).
- **Results:** [`f8-results.md`](f8-results.md).

## Level 1 — unit tests (both builds)

### `tests/test-cbor` → `test-cbor: all checks passed`

| # | Required |
|---|---|
| K1 | Encoding matches RFC 8949 App. A for: 0, 23, 24, 100, 1000, 1000000, 2^32, 2^64−1; −1, −100; `h''`, `h'01020304'`; `""`, `"a"`, `"IETF"`; `[]`, `[1,2,3]`; `{}`; false, true, null |
| K2 | Map keys are emitted in canonical order: `{"b":1,"a":2,"aa":3}` encodes as a, b, aa |
| K3 | Decoding the K1/K2 encodings gives the same values, and re-encoding gives the same bytes |
| K4 | Refused: non-shortest integer, length or count (e.g. `0x1817`) |
| K5 | Refused: indefinite-length string, array or map |
| K6 | Refused: map keys out of order, duplicate keys, non-text keys |
| K7 | Refused: tags, floats (half, single, double), `undefined`, other simple values |
| K8 | Refused: invalid UTF-8 (overlong form, surrogate, > U+10FFFF, truncated) |
| K9 | Refused: nesting depth 9; more than 1 024 entries in a container; trailing bytes; truncated input |

### `tests/test-control` → `test-control: all checks passed`

Runs in process over `socketpair`, on a real `ClientDestination` whose
`io_context` runs in its own thread.

| # | Required |
|---|---|
| C1 | `hello v=1` → `hello v=1`, `impl="i2pd-inim"`, `ops` lists the six operations |
| C2 | First message not `hello` → `error hello_required`, connection closed; `v=2` → `error version`, closed |
| C3 | Frame length 0 or 65 536, or non-canonical CBOR → `error bad_frame`, closed |
| C4 | Unknown op → `unknown_op`; unknown `dest` → `unknown_dest`; missing, extra or wrong-size argument → `bad_args`; the connection stays open |
| C5 | `keyring.set` → ok; `GetKeyRingKey` in the destination returns the key. `keyring.remove` → ok with `ecies_sessions` [n, m]; the key is gone. A zero key → `bad_args` |
| C6 | `allowlist.set` true → enabled; `allowlist.add` two keys → `allowed=2`; `allowlist.remove` one → `allowed=1`, `revoked` present; `status` reports `enabled=true`, `keys=1`, and all four drop counters |
| C7 | Peer uid ≠ the server's allowed uid → connection closed before any reply |
| C8 | Responses carry the request `id`; two requests in flight both get answers |
| C9 | No key material in the log: the log text captured during C5/C6 does not contain the base64 or hex of any key used |

### `tests/test-i2cp-unix` → `test-i2cp-unix: all checks passed`

| # | Required |
|---|---|
| U1 | `I2CPServer` on a Unix path: the socket file has mode `0600`; a client connects, sends protocol byte + GetDate, and receives SetDate |
| U2 | `AdoptSocket (fd)` with a `socketpair` end: the same exchange works |
| U3 | A path that exists and is not a socket → the constructor throws; nothing is deleted |
| U4 | A stale socket file (nobody listening) is replaced; a live socket (another server listening) → the constructor throws |
| U5 | Listen policy: `enabled` with no unix path and `tcp=false` → refused; with a unix path → unix only; `tcp=true` → TCP allowed |
| U6 | Peer uid ≠ the server's allowed uid → the I2CP connection is closed, no SetDate |

### Mutation check before acceptance

Each mutant must make a unit test fail.

| Mutant | Change |
|---|---|
| M1 | The decoder accepts a non-shortest integer |
| M2 | The decoder accepts unsorted map keys |
| M3 | No peer-uid check (control channel: C7; I2CP: U6) |
| M4 | Socket file created without the mode restriction |
| M5 | Unknown keys in a request are ignored |
| M6 | `keyring.remove` does not call `RemoveKeyRingKey` |
| M7 | Listen policy allows TCP without `i2cp.tcp` |

## Level 2 — stand modes

In both modes, `cli` (and in `ctl2` also `srv`) run I2CP only on a Unix socket
(`i2cp.unixsocket`, no `i2cp.tcp`) and the control channel on
`inim.control.unixsocket`. No key-ring preload, no test trigger files: no
`inim.test.*` option in their configs (criterion 0 of each mode). All other
stand modes set `i2cp.tcp = true` and keep their TCP port.

### Common criteria

| # | Criterion |
|---|---|
| S1 | The router log has `I2CP: listening on unix socket` and no `Starting I2CP at` TCP line. A TCP connect to the I2CP port (7654 on `cli`, 7655 on `srv`) is refused. |
| S2 | The I2CP and control socket files have mode `0600`. |
| S3 | Another user (`nobody`, via `runuser` or `sudo -n`) cannot use either socket, checked per layer. **File layer:** a connect fails with `EACCES` (the sockets sit in a directory of mode `0711`, so the file mode is what stops it). **Peer-uid layer:** with the socket file opened to `0666` by the probe for this check only, the router accepts and closes the connection without any reply (I2CP: no SetDate; control: no hello), and its log has the refusal line with that uid; the mode is then back at `0600`. |
| S4 | Control `hello v=1` is answered with `v=1`, `impl=i2pd-inim`, six operations. **Addendum 2026-12-08 (F-5, patch `0009`):** `hello` now also lists `subscribe` and `unsubscribe`; S4 checks that the six F-8 operations are present (`f8ops=6/6`). The F-8 run of record (CI 47875968196) used the original wording and passed it. |

### `ctl1` — key ring over the control channel (E-1 case 4 through the production path)

`srv` is the E-1 server tunnel (Encrypted LS2, DH auth for the client
credential, its LeaseSet key known as in case 4). The client is the probe's
I2CP session on `cli` over the Unix socket.

| # | Criterion |
|---|---|
| 1 | Before any key: resolve `srv`'s b33 → `result=1` (empty key ring, fail closed). |
| 2 | `keyring.set` (dest = session, blinded = `srv`'s blinded identity, key = client credential, static = [`srv` LeaseSet key]) → `ok`. |
| 3 | Resolve → `result=0`, identity = `srv.keys`. |
| 4 | Streaming SYN to `srv` answered (two-way ECIES session). |
| 5 | `keyring.remove` → `ok`, `ecies_sessions` = [≥ 1, 0]. |
| 6 | Resolve after the removal → `result=1`. |
| 7 | `status` → `ok`, `ready=true`. |

Criterion 0: no `inim.test.*` option in `cli`'s config.

### `ctl2` — allowlist over the control channel (F-4 revoke through the production path)

The owner is an I2CP session on `srv` over the Unix socket, as in the ADR-018
modes, with `inim.requireClientAuthLeaseSet=true` and **no** allowlist option.
The client is on `cli`, with its key ring set over `cli`'s control channel.

| # | Criterion |
|---|---|
| 1 | Over `srv`'s control channel: `allowlist.set` true → `enabled=true`; `allowlist.add` [client static key] → `allowed=1`. |
| 2 | Client resolves; `ctl2-ping` reaches the owner; the owner's `ctl2-pong` reaches the client within 30 s (two-way). |
| 3 | `allowlist.remove` [client static key] → `allowed=0`, `revoked ≥ 1`, `ecies_sessions` = [≥ 1, 0]. |
| 4 | Session A is destroyed; a new session B with the same static key sets its key ring over `cli`'s control channel and resolves. `ctl2-ping2` from B (a New Session from the removed key) → the owner receives nothing within 30 s; `status` → `drops.not_allowlisted ≥ 1`. |
| 5 | `srv.log` from ping2: an F-4 drop line with `not_allowlisted ≥ 1`, `lines ≤ 3`, and 0 per-packet failure lines. |

Criterion 0: no `inim.test.*` option in `srv`'s or `cli`'s config, and no
option-driven `F-4 inbound allowlist enabled` line in `srv.log` (the allowlist
comes from the control channel only).

## Run-level

- All modes pass in one CI run: 17 existing + `ctl1`, `ctl2` = 19.
- V1–V8 ok, with V7/V8 extended to `ctl*`:
  - `ctl1`: `srv` identity = `Local address` in `srv.log`, as in E-1;
  - `ctl2`: the F-12 store hash, as in ADR-018.

## Out of scope

- **F-5 events** (next patch).
- **Android `socketpair` wiring in JNI** (F-10). It is covered here by U2 and
  the `AdoptSocket` unit tests.
- **Windows named pipes.**

## Amendment — patch `0015`: start errors stop the router (2026-12-11)

Owner decision 2026-12-11 (ADR-008). Criteria fixed before the first CI run
that contains `0015`; that run is the F-7 run of record (patches `0014` and
`0015` together). AC-P1-F08 stays COMPLETE; the amendment is verified when
that run has `test-i2cp-unix: all checks passed` and
`f7-surface-check (regular|hooks): all checks passed` in `build.log` in both
images, and 25/25 e1 modes PASS.

### Unit — `tests/test-i2cp-unix` (both builds)

| # | Required |
|---|---|
| U7 | `UnixSocketPathError`: an absent path and a stale socket → ""; a regular file → "not a socket"; a live socket → "another process listens"; empty or too long → refused; the check deletes nothing (the regular file keeps its content, the stale socket stays) |
| U8 | `LocalServersStartError`: nothing configured, valid paths, `i2cp.tcp` without a path, a stale socket → ""; I2CP enabled without a path or TCP → names I2CP and `i2cp.unixsocket`; a bad I2CP path → names I2CP only; a bad control path → names the control channel only; both bad → both named; I2CP off → its path is not checked |

### Runtime — rows D of `i2pd-fork/scripts/f7-surface-check.py` (both images)

The real binary, offline, as in the F-7 surface check.

| # | Required |
|---|---|
| D1 | `i2cp.enabled` without `i2cp.unixsocket` and `i2cp.tcp` → exit ≠ 0, the F-8 line on stderr and in the log, stopped before NetDB |
| D2 | `i2cp.unixsocket` is a regular file → as D1; the file is untouched |
| D3 | Another process listens on `i2cp.unixsocket` → as D1; its socket still exists and answers |
| D4 | `inim.control.unixsocket` is a regular file → as D2 |
| D5 | Another process listens on `inim.control.unixsocket` → as D3 |
| D6 | `i2cp.unixsocket` in a missing directory → exit ≠ 0 after the client context, with `Daemon: Shutting down` (clean shutdown), F-8 line on stderr and in the log |
| D7 | `inim.control.unixsocket` in a missing directory → as D6 |
| D8 | Stale sockets at both paths → the router starts; I2CP answers on the replaced socket |

### Mutations (local, before the first run)

| Mutant | Change | Expected red |
|---|---|---|
| M8 | Pre-NetDB check disabled | D1–D5 (stopped only after NetDB) |
| M9 | Stop after the client context disabled | D6, D7 (router keeps running) |
| M10 | The path check accepts a regular file | U7; D2, D4 (the router would delete the file) |
| M11 | The control path not checked before NetDB | U8; D4, D5 |

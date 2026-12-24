# F-8 — I2CP and the control channel over local sockets

**Status: implemented** (fork patch `0008`).

- **Spec:** v0.11, App. A F-8 and F-5/F-8 (§0.6), §3, §7.9 B, §7.10.
- **ADRs:** ADR-003 (CBOR profile), ADR-008 (embedding and thread rule), ADR-018.
- **Criteria:** [`f8-test-matrix.md`](f8-test-matrix.md). **Results:** [`f8-results.md`](f8-results.md).

Scope of this patch:

- I2CP reachable only through a local socket;
- the control channel transport, framing and encoding;
- the commands the core needs today: the F-1 key ring and the F-4 allowlist at
  run time, plus status.

The events of F-5 (`leaseset_published`, `leaseset_verified`, tunnel readiness,
peer sessions, auth-failure counters) come next, on this same channel. The
frame format reserves them (`"t": "ev"`).

## 1. Transport

| | I2CP | Control channel |
|---|---|---|
| Desktop / headless (child process) | Unix stream socket, `i2cp.unixsocket = <path>` | Unix stream socket, `inim.control.unixsocket = <path>` |
| Android (embedded library) | `I2CPServer::AdoptSocket (fd)` — one end of a `socketpair (AF_UNIX, SOCK_STREAM)` made by the JNI glue (F-10) | `InimControlServer::AdoptSocket (fd)`, same |
| TCP | only with `i2cp.tcp = true` (INIM default **false**) | never |

Rules:

- **No TCP by default.** If `i2cp.enabled = true`, the I2CP server needs
  `i2cp.unixsocket` or `i2cp.tcp = true`, otherwise the router refuses to
  start (exit status 1, before NetDB; patch `0015`, see "Start errors" below).
  When `i2cp.unixsocket` is set, the TCP listener is not opened at all.
- **Socket files.** Each file is created with mode `0600` (umask 0177 at bind,
  then `chmod`). An existing path is removed only if it is a socket that
  nobody answers on. A path that is not a socket, or a socket that answers,
  stops the router with an error, before NetDB; nothing at that path is
  touched (patch `0015`).
- **Start errors (amendment, patch `0015`, owner decision 2026-12-11).** Every
  start error of I2CP or the control channel stops the router with exit status
  1 and one line on stderr and in the log (`INIM fork F-8: …`). The listen
  policy and both socket paths are checked in `Daemon_Singleton::start` before
  NetDB (`LocalServersStartError`, which uses the same `UnixSocketPathError`
  as `ListenUnixSocket`); an error found only when the servers start (a missing
  directory, an I2CP TCP port in use, a race) is recorded by `ClientContext`
  (`GetLocalServersError`) and the router stops right after the client
  context, with a clean shutdown. Patch `0008` reported these errors only with
  `ThrowFatal`, which does nothing on Linux: the router kept running without
  that server ([f7-surfaces.md §4](f7-surfaces.md)). Criteria: U7, U8, D1–D8
  in [`f8-test-matrix.md`](f8-test-matrix.md).
- **Peer check.** On accept, the peer's uid (`SO_PEERCRED`) must equal the
  router's effective uid; otherwise the connection is closed and logged with
  the uid only. File mode and peer uid are two separate layers. An adopted
  `socketpair` fd is in-process and passes the same check.
- **No abstract sockets.** Android's abstract namespace has no file
  permissions, so INIM never uses it. Embedded mode uses `socketpair` only.
- **Windows.** Out of scope here: named pipes, later in F-10. The I2CP server
  of the fork now uses POSIX calls (`geteuid`, `SO_PEERCRED`); a Windows build
  of the fork needs the F-10 work first.
- **Embedded mode.** The control server keeps a work guard on its
  `io_context`: with no Unix path (adopted sockets only) there is no pending
  accept, and without the guard the thread would leave `run()` at once. Found
  by `test-control` on its first run.

## 2. Framing

One frame is a 4-byte big-endian length L (1 ≤ L ≤ 65 535) followed by L bytes
holding exactly one CBOR data item. Any of the following is a protocol error:

- L = 0 or L > 65 535;
- bytes left over after the item;
- an item that breaks the profile (§3).

The router answers a protocol error with an `error` frame where it can, then
closes the connection.

## 3. CBOR profile (proposed as the INIM profile, ADR-003)

RFC 8949 §4.2.1 "core deterministic encoding", restricted:

- **Arguments.** Preferred, shortest form for every integer, length and count.
- **Lengths.** Definite only; indefinite lengths are refused.
- **Map keys.** Text strings only, unique, sorted by the bytewise order of
  their encoded form. For text keys this means shorter keys first, then byte
  order.
- **Allowed types:** unsigned and negative integers (major 0/1), byte strings
  (2), UTF-8 text (3, validated: no overlong forms, no surrogates, ≤ U+10FFFF),
  arrays (4), maps (5), and `false` / `true` / `null`.
- **Refused:** tags (6), floating point, `undefined`, all other simple values.
- **Limits.** Nesting depth ≤ 8 and ≤ 1 024 entries per container.

The decoder accepts only input that is already in this form. A non-canonical
encoding is refused, not normalised, so two parties can never disagree on the
bytes of the same message.

## 4. Messages (protocol version 1)

Every message is a map with a text field `t`. Keys appear here in readable
order; on the wire they are sorted (§3).

### Handshake

The client sends the first message:

```text
{ t: "hello", v: 1 }
```

The router answers with the list of operations it supports:

```text
{ t: "hello", v: 1, impl: "i2pd-inim", ver: "<i2pd version>", ops: [ ... ] }
```

The following cases end in `{ t: "error", err: ..., msg: ... }` and a closed
connection:

| Case | `err` |
|---|---|
| Any other first message | `hello_required` |
| An unsupported `v` | `version` |

### Requests and responses

| Direction | Message |
|---|---|
| Client → router | `{ t: "req", id: <uint>, op: <text>, ...args }` |
| Router → client | `{ t: "res", id, ok: true, ...result }` |
| Router → client | `{ t: "res", id, ok: false, err: <code> }` |

- Responses may arrive out of order; `id` pairs them with their requests.
- Unknown keys in a request are refused (`bad_args`), so a typo cannot be
  silently ignored.
- All keys and identities are 32-byte byte strings (`bstr32`).
- `netdb.get` (F-13, [f13-netdb.md](f13-netdb.md)) sends `{ t: "part", id, … }`
  frames before its response; no other operation does.

| `op` | Arguments | Result | Effect |
|---|---|---|---|
| `keyring.set` | `dest`, `blinded`, `key`, optional `static` [bstr32…] | — | F-1: `SetKeyRingKey`; with `static`: `SetKeyRingSessionKeys` |
| `keyring.remove` | `dest`, `blinded` | `removed` (bool: an entry existed), `ecies_sessions`: [before, after] | F-1: `RemoveKeyRingKey`: entry zeroised, cached LeaseSet evicted, sessions of the linked static keys closed (patch 0024: with the allowlist on and the key still on it they are only no longer sent over, and received over for 180 s more) |
| `allowlist.set` | `dest`, `enabled` (bool) | `enabled` | F-4 on or off |
| `allowlist.add` | `dest`, `keys` [bstr32…] | `allowed` (count) | F-4 `AddAllowedStaticKeys` |
| `allowlist.remove` | `dest`, `keys` [bstr32…] | `allowed`, `revoked`, `ecies_sessions`: [before, after] | F-4 `RemoveAllowedStaticKeys`: removes the keys and revokes their sessions and tag sets |
| `status` | `dest` | `ready`, `ecies_sessions`, `allowlist`: {`enabled`, `keys`}, `drops`: {`not_allowlisted`, `anonymous`, `elgamal`, `auth_failed`} | read-only |

Argument meanings:

- `dest` is the ident hash of a local destination: an I2CP session's
  Destination or a tunnels.conf destination.
- `blinded` is the remote blinded identity `SHA256(sigtype ‖ signing key)`, the
  F-1 key-ring key.
- `key` is the client-auth X25519 private key.
- A key of all zero bytes is refused (`key`, every `static` and `keys` entry).
- `keys` holds 1 … 1 024 entries, `static` 1 … 16.

Error codes:

| `err` | Meaning |
|---|---|
| `hello_required` | First message is not `hello` |
| `version` | Unsupported protocol version |
| `bad_frame` | Framing or CBOR profile violated; the connection is closed |
| `bad_args` | Missing, extra or malformed arguments |
| `unknown_op` | No such operation |
| `unknown_dest` | No local destination with this ident hash |
| `stopped` | No result within 10 s (the destination stopped while the request ran) |

Protocol errors outside a request:

- A message that is not a map with a text `t` → `error bad_frame`, closed.
- `hello` with keys other than `t` and `v` → `error bad_args`, closed.
- After the handshake, a message whose `t` is not `req`, or a `req` without a
  uint `id` → `{ t: "error", err: "bad_args", msg }`; the connection stays
  open.

Every `error` frame carries a short `msg` (never input bytes).

Events (F-5, next patch): `{ t: "ev", ev: <name>, dest, ... }`, sent only after
a `subscribe` request.

## 5. Threading (ADR-008 rule)

The control channel runs on its own `io_context` thread. A request goes through
these steps:

1. The control thread decodes and checks the request.
2. It resolves `dest`:
   - `ClientContext::FindLocalDestination`, which is mutex-guarded;
   - otherwise I2CP sessions, looked up **in the I2CP server's thread**.
3. It posts the operation into that destination's `io_context`. All F-1 and
   F-4 state is mutated there.
4. The result is posted back to the control thread, which writes the
   response.

The control thread never touches `m_ECIESx25519Sessions`, `m_ECIESx25519Tags`,
the key ring or the remote LeaseSet cache.

## 6. Logging and secrets

The router never logs, and never echoes in a response, any of the following:

- client-auth private keys;
- static keys;
- frame contents.

Log lines name the operation, the local destination (base32) and the outcome.
The same rule as F-1/F-4 applies.

## 7. What this replaces

The test-only hooks of patches `0003` and `0005` remain for the E-1 and F-4
modes:

- key-ring preload;
- key-removal trigger file;
- allowlist trigger file.

The production path is this channel. The new stand modes `ctl1` and `ctl2` run
the same scenarios (E-1 case 4, F-4 revoke) through it, with I2CP over a Unix
socket and no TCP listener.

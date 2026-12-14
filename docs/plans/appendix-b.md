# Appendix B — the Secret LeaseSet I2CP options, verified (design)

Spec v0.12 Appendix B lists the I2CP options that govern a Secret LeaseSet
and asks, for each row, for "observed behavior on the pinned fork, a
two-router test, and log evidence that does not expose secrets". This plan
covers rows B-01 … B-07 (register AC-P1-B01 … AC-P1-B07) in one stand mode,
`apb`, and adds fork patch `0020` where the fork did not do what the row asks.

- **Criteria:** [`appendix-b-test-matrix.md`](appendix-b-test-matrix.md),
  fixed before the first CI run.
- **Lanes:** L1 (patch `0020`), L2 (stand mode `apb`). Owner decisions of
  2026-12-14: B-04, B-05 and B-07 are verified by test rather than marked
  N/A; B-01/B-03 are fixed in the fork rather than by changing the spec text.
- **CI:** the same change splits the `e1` job into three parts
  ([`ci-e1-parts.md`](ci-e1-parts.md)); `apb` runs in part 3.

## 1. What INIM uses, and what the router does today

Over I2CP the core builds and signs the Encrypted LeaseSet2 itself (ADR-018);
the router checks it (F-12) and publishes it. The options of a router-built
LeaseSet (`i2cp.leaseSetType`, `…EncType`, `…AuthType`, `…Client.dh/psk.nnn`)
are read by i2pd only for `tunnels.conf` destinations, which exist only in the
test image (F-7). Read from the code of fork patches `0001–0019`:

| Row | Option | Appendix B asks | Fork `0001–0019` |
|---|---|---|---|
| B-01 | `i2cp.leaseSetType` (5) | Mandatory; reject sessions without it | A session with `inim.requireClientAuthLeaseSet=true` (F-12) refuses every LeaseSet that is not an Encrypted LS2 with per-client auth. The core sets it on every session (ADR-018 C-4). **A session without it is created and may publish an ordinary, public LeaseSet.** |
| B-02 | `i2cp.leaseSetEncType` (4) | ECIES-X25519 default | F-12 reads the LeaseSet with the session's own X25519 key and requires the inner LS2 to list it; without a type-4 key the LeaseSet is refused. Other key types next to it are not refused (the core lists none). |
| B-03 | `i2cp.leaseSetAuthType` (1, DH) | Mandatory 1 | Refused without per-client auth. **A PSK-authorized LeaseSet whose pre-shared key equals the session's X25519 private key decrypts and is accepted**: F-12 checks that client auth is present, not that it is DH. |
| B-04 | `i2cp.leaseSetClient.dh.nnn` | Not used over I2CP | Not read for I2CP sessions. |
| B-05 | `i2cp.leaseSetClient.psk.nnn` | Not used | Not read for I2CP sessions; a PSK LeaseSet is refused unless its key is the session's own (B-03). |
| B-06 | `i2cp.leaseSetPrivKey` | Rejected by the fork | A session that sets it is refused at creation (patch `0002`); a reconfigure does not read it. |
| B-07 | `i2cp.leaseSetSecret` | Out of scope | Absent from the i2pd 2.61.0 sources; nothing reads it. |

Only processes that can open the router's I2CP socket can open a session
(F-8: Unix socket mode 0600 or an adopted socket), i.e. the core. The two gaps
therefore matter only if the core has a defect, but then they expose the
Destination: a public LeaseSet, or a LeaseSet the core did not mean to
authorize that way.

## 2. Fork patch `0020` (L1)

Two checks, both fail-closed, both only for the I2CP path.

**Session options (B-01, B-03).** `I2CPSessionOptionsError (params)` returns
the reason a session is refused, or nothing. A session that can publish its
LeaseSet must set `inim.requireClientAuthLeaseSet=true`, and may not ask for
another LeaseSet type than 5 or another auth type than 1:

- "can publish" is read exactly as the destination reads it: an I2CP session
  starts public; `i2cp.dontPublishLeaseSet` makes it private only if it parses
  as a boolean and is true (i2pd ignores an unparsable value, so the session
  stays public);
- `inim.requireClientAuthLeaseSet` is read as `I2CPDestination` reads it (an
  unparsable value is false);
- `i2cp.leaseSetType`, if present, must parse and be 5; `i2cp.leaseSetAuthType`,
  if present, must parse and be 1.

A session that never publishes (`i2cp.dontPublishLeaseSet=true`) is not
restricted: its LeaseSet is never stored on a floodfill.

`CreateSession` calls it after the `i2cp.leaseSetPrivKey` check and refuses
with `SessionStatus` 4 (refused) and one log line
`I2CP: B-01/B-03: session refused: <reason>`.

`ReconfigureSession` can make a private session public (i2pd's `Reconfigure`
reads `i2cp.dontPublishLeaseSet`). `I2CPReconfigureOptionsError (isPublic,
requireClientAuth, opts)` refuses a reconfigure that would make a session
public that does not require client auth (the result computed exactly as
`Reconfigure` computes it); the session gets `SessionStatus` 3 and the log line
`I2CP: B-01/B-03: reconfigure refused: <reason>`. The require option itself is
read only at creation, so a reconfigure cannot switch it off.

**DH, not PSK (B-03).** `LeaseSet2` records which client-auth scheme an
Encrypted LS2 used (DH or PSK) when its auth data is read. F-12 with
`inim.requireClientAuthLeaseSet=true` refuses a LeaseSet whose scheme is not
DH: `per-client auth is PSK, not DH (this session requires DH client auth)`.
Without the option the behaviour stays stock-compatible (as F-12 row L7).

The client side (a remote LeaseSet read with the key ring, F-1) keeps
"per-client auth present": a PSK LeaseSet decrypts there only if its owner
knows the client's private DH key.

**Unit tests (patch `0020`).** A new `test-i2cp-session-options` (rows P1–P4)
and row L11 in `test-i2cp-els`; see the matrix. A new V2 marker in
`ci-evidence.sh` and the two `make`/run lines of the build job.

## 3. Stand mode `apb` (L2)

Four routers as in every mode (ff1, ff2, srv, cli; netid 77, loopback, NTCP2).
srv and cli have I2CP on Unix sockets and the control channel (F-8). The
probe plays the core: it opens the sessions, builds every LeaseSet with
`e1-keyhelper`, and sets C's key ring over cli's control channel.

Each session that gets as far as a LeaseSet has its own Destination, so the
floodfills' logs show for every one whether it was published (a refused
LeaseSet must never reach a floodfill). Refused LeaseSets are handed over one
at a time, so each refusal line in srv.log belongs to one session.

| Session | Router | Options | LeaseSet handed over | Expected |
|---|---|---|---|---|
| S0 | srv | require | Encrypted LS2, DH, lists C | accepted (first accept line: V7) |
| C | cli | require | Encrypted LS2, DH | accepted; key ring entries for S0, S4, S5, S7 |
| X ×5 | srv | none; require=false; require=yes; require + type 3; require + auth 2 | — | refused at creation (`0020`) |
| N | srv | dontPublishLeaseSet=true | type-3 LS2 | created, never published; reconfigure to public refused (`0020`) |
| R2a, R2b | srv | require | type-3 LS2; type-1 LeaseSet | refused (F-12) |
| R3a, R3b | srv | require | Encrypted LS2 without an X25519 private key; with another X25519 key | refused (F-12) |
| R4a, R4b, R4c | srv | require | no client auth; PSK with random keys; PSK whose key is the session's own | refused; R4c only with `0020` |
| S4 | srv | require + `i2cp.leaseSetClient.dh.000` naming C's credential | DH, does not list C | accepted; C cannot read it |
| S5 | srv | require + `i2cp.leaseSetClient.psk.000` | DH, lists C | accepted; C reads it |
| P6a, P6b | srv; cli | require + `i2cp.leaseSetPrivKey`; dontPublish + `i2cp.leaseSetPrivKey` | — | refused at creation (`0002`) |
| S7 | srv | require + `i2cp.leaseSetSecret` | DH, lists C | accepted under the store hash without a secret; C reads it by its b33 |

S0 is also reconfigured with `inim.requireClientAuthLeaseSet=false` and then
hands over a type-3 LS2 unasked: the reconfigure is accepted (it changes
nothing that matters) and the LeaseSet is refused, S0's Encrypted LS2 staying
published. C and S0 exchange a datagram each way (ECIES-X25519 on both ends,
B-02).

Secrets (every Destination's keys, LeaseSet keys, credentials) stay in files
under `E1MAT` or go to the probe by environment and into `E1_SECRET_ITEMS` for
the secret scan, as in every mode.

## 4. Before and after

The probe is run on the `0001–0019` binary too: rows 1, 2 and 5 must FAIL
there (a session without the option is created; the reconfigure is accepted;
R4c is accepted), and with them rows 10 and 12, because what gets through is
published; every other row passes. This shows the rows test the gaps, not
something the old fork already did.

## 5. Not covered

- `tunnels.conf` destinations (router-built LeaseSets): test image only (F-7);
  their options are i2pd's.
- Key types other than 4 next to the session's X25519 key (e.g. ML-KEM hybrid
  types on OpenSSL ≥ 3.5): not refused by the fork; the core lists only
  type 4 (ADR-021).
- The client-side DH-vs-PSK distinction (see §2).

# F-4 test matrix — router-level allowlist by ECIES-X25519 static keys

Criteria for fork requirement F-4 (spec v0.11, Appendix A F-4, §7.6, §0.6 "F-4").
Design: [`f4-interception-point.md`](f4-interception-point.md). Patches: `0004` (F-4),
`0005` (test-only allowlist control). The criteria were fixed before the first run
and are not revised after a run.

## Level 1 — unit test `tests/test-allowlist` (patch 0004)

Real ECIES-X25519 New Session messages built by one in-process destination and
handled by another. Runs in CI job `build` (regular and test-hook builds).

| # | Scenario | Pass condition |
|---|---|---|
| U1 | Allowlist disabled (default) | New Session accepted, payload delivered; an anonymous New Session is delivered too (stock behaviour) |
| U2 | Enabled, unknown static key | No session, no payload; `not_allowlisted` +1 |
| U3 | Enabled, anonymous New Session (zero static key) | No payload; `anonymous` +1 |
| U4 | Enabled, allowlisted key claimed by a sender without its private key | Payload AEAD fails: no session, no payload; `auth_failed` +1 (a match is a pre-filter, not authentication) |
| U5 | Enabled, allowlisted key | Session registered, payload delivered |
| U6 | `RemoveAllowedStaticKeys` with the U5 session established | Returns 1; session terminated and removed; the next New Session from that key dropped (`not_allowlisted` +1) |
| U7 | Key added again (`AddAllowedStaticKeys`) | New Session accepted |
| U8 | Enabled, ElGamal/AES new session | Dropped; `elgamal` +1; no payload |
| U9 | Options | `inim.allowlist=true` enables, `false` disables; a key that is not 32 bytes of base64 is ignored (sender stays refused) |

The test must fail when the gate, the revocation, the ElGamal drop or the
anonymous classification is removed (checked by mutation before acceptance).

## Level 2 — stand cases on the E-1 test network

Same loopback network, routers and Secret Destination as E-1
([`e1-test-matrix.md`](e1-test-matrix.md)); the probe holds the right client-auth
key, so it can always resolve srv. Additionally:

- srv's server tunnel has `inim.allowlist = true` and one key
  `inim.allowlist.key.000`;
- the probe's LeaseSet X25519 key (its ECIES static key) is generated before the
  stand; its public half is the allowlisted key in `f4allow` and `f4revoke`; in
  `f4deny` srv allowlists a different random key;
- `f4revoke` enables the test-only trigger file `inim.test.allowlistctl` on srv.

Common to all three modes:

- **C1** srv.log contains `Destination: F-4 inbound allowlist enabled, 1 key(s)`
  (F-4 active, positive marker).
- **C2** resolve1 returns `result=0` and srv's identity: LeaseSet lookups are not
  affected by the allowlist.
- E-1 process rules apply (identity, windows, no secrets, V7, V8).

### `f4allow` — allowlisted sender

1. The streaming SYN is answered by srv (New Session accepted, NewSessionReply sent).
2. srv receives send1 within `[send1 .. +15 s]`.
3. No F-4 drop line in srv.log from the SYN on.

### `f4deny` — sender not in the allowlist

1. The streaming SYN is not answered within 30 s (no session).
2. srv.log has an F-4 drop line (`F-4 inbound allowlist dropped …`) after the SYN
   with `not_allowlisted ≥ 1` — the positive marker that the probe's New Session
   reached srv and was dropped by F-4. Without it the case FAILs.
3. With item 2 present: no srv receipt of send1 in `[send1 .. +15 s]`.
4. At most 3 drop lines (one per 60 s, first at once) — no per-packet logging.
5. No `Can't handle ECIES-X25519-AEAD-Ratchet message` and no
   `Payload section AEAD verification failed` line in srv.log from the SYN on.

### `f4revoke` — key removed with an established session

1. Session A: the SYN is answered; srv receives send1 within 15 s.
2. The probe writes `remove <its key>` to srv's trigger file. srv logs exactly one
   `INIM test hook: allowlist remove of 1 key(s) for <first 8 chars of the probe key>, allowed=A->B, ecies_sessions=N->M`
   with B < A, N ≥ 1 and M < N (the live session was revoked).
3. send2 on session A after the removal: no srv receipt in `[removal .. +30 s]`.
4. Session A is destroyed; session B (new I2CP session, same static key) resolves
   srv (`result=0`, identity == srv), its SYN is not answered, and srv.log has an
   F-4 drop line after the removal with `not_allowlisted ≥ 1`.
5. No srv receipt of send3 (session B) in `[send3 .. +15 s]`.

### Regression

All ten E-1 modes pass unchanged on the same build (allowlist disabled by default).

## Out of scope here

- Runtime allowlist management over the control channel (F-8) and events (F-5).
- Anonymous and ElGamal senders on the stand: an I2CP client cannot produce them;
  covered by U3 and U8.
- The core-side allowlist and destination migration (§6.5, §7.6) — Phase 4.

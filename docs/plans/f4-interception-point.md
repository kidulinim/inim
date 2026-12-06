# F-4 design — inbound allowlist by ECIES-X25519 static key

**Status: implemented** — `i2pd-fork/patches/0004` (F-4) and `0005` (test-only control).
Criteria: [`f4-test-matrix.md`](f4-test-matrix.md). Spec: v0.11 Appendix A F-4, §7.6,
§7.9 B.3, §0.6 "F-4".

## What it does

A local destination with the allowlist enabled accepts a new inbound ratchet
session only from senders whose ECIES-X25519 static public key is allowlisted.
The router learns the sender only from that key; the key set comes from the
contact's ContactCard (`ecies_static_pub[]`, §6.5).

## Interception point

`ECIESX25519AEADRatchetSession::HandleNewIncomingSession` (i2pd 2.61.0):

1. Elligator-decode the ephemeral key, DH with the destination's key, decrypt
   the 48-byte flags/static section → `fs[32]` = the sender's static key
   (all-zero for an anonymous New Session).
2. **F-4 gate here** — the static key is known and no payload byte has been
   decrypted:
   - zero key → drop (`anonymous`);
   - key not allowlisted → drop (`not_allowlisted`);
   - allowlisted → continue.
3. Static DH (`ss`), payload AEAD. If it fails for an allowlisted key, the key
   was claimed but not proven → drop (`auth_failed`). Only after the payload
   AEAD succeeds is the session registered (`AddECIESx25519Session`) and the
   payload handed on (`HandlePayload`). A match is a pre-filter; acceptance
   requires proof of the private key.

`GarlicDestination::HandleGarlicMessage`: an **ElGamal/AES** new session carries
no static key, so with the allowlist enabled it is dropped after the ElGamal
block is recognised (`elgamal`). INIM destinations use ECIES only; this closes
the path for misconfigured ones.

Not gated, by design:

- Existing-session messages (session tags): tags exist only for sessions that
  passed the gate or that this destination initiated itself.
- New Session Replies to sessions this destination initiated.
- One-time tags for LeaseSet lookup replies (`SubmitECIESx25519Key`) — lookups
  keep working with the allowlist enabled (stand criterion C2).

## Drops

- Nothing is sent back; a drop gives no oracle.
- Counted per reason (`not_allowlisted`, `anonymous`, `elgamal`, `auth_failed`).
  At most one log line per 60 s (the first drop after a quiet minute at once),
  with the totals; no per-packet line, no key material. The upstream per-packet
  error line `Can't handle ECIES-X25519-AEAD-Ratchet message` is suppressed for
  policy drops.
- Drops do not advance the upstream new-session rate limiter (200 ms), so a
  flood of refused New Sessions cannot delay an allowlisted one.
- Failures before the gate (Elligator, ephemeral DH, flags/static AEAD) keep
  their upstream per-packet log lines; they are not allowlist decisions.

## Configuration and API

| Item | Meaning |
|---|---|
| `inim.allowlist = true` | enable (default false = upstream behaviour); I2CP session option or tunnels.conf |
| `inim.allowlist.key.nnn = <base64>` | initial static public keys; a value that is not 32 non-zero bytes is ignored (that sender stays refused) |
| `AddAllowedStaticKeys (keys)` | add at runtime |
| `RemoveAllowedStaticKeys (keys)` | remove a contact's key set and revoke the sessions and tag sets keyed by it (`RevokeECIESx25519Session`); destination thread only; returns sessions revoked |
| `GetNumInboundDrops (reason)` | counters (for F-5 events later) |

Runtime management by the core goes over the control channel (F-8). Until then
the stand uses the test-only trigger file `inim.test.allowlistctl` (patch 0005):
`add|remove <key b64>...`, one log line with allowed keys and ECIES sessions
before/after.

## Thread model

The allowlist set is guarded by its own mutex (lookups from the destination
thread, changes from any thread). Session and tag maps belong to the destination
thread, so `RemoveAllowedStaticKeys` must run there (ADR-008), like
`RemoveKeyRingKey` (F-1).

## Relation to F-1

F-1 revokes sessions keyed by the static keys linked to a key-ring entry (my
access to a contact's Destination). F-4 revokes sessions keyed by allowlisted
keys (a contact's access to mine). Both use `RevokeECIESx25519Session`; a
contact's revocation (§7.9 B.3) does both.

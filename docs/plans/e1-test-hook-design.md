# Design note: test-only key-ring hooks for E-1 (patch 0003)

**Status: implemented** (`i2pd-fork/patches/0003`), compiled only with
`-DINIM_TEST_HOOKS`, never shipped.

E-1 needs to fill the client's key ring and to remove an entry from a running
router. The production path for both is the F-8 control channel, which does not
exist yet; restarting the router instead would wipe the LeaseSet cache and the
ECIES sessions that cases 4 and 5 must observe. Two test-only hooks cover this.

## Key-ring preload — `inim.test.keyring=<path>`

- Read at destination start (`ClientDestination::Start` and
  `I2CPDestination::Start`), work posted to the destination's own thread.
- JSON list of `{blinded_ident_b64, key_b64, peer_static_keys_b64[]}`.
- Strict parsing: a broken or wrong-length base64 value in any field
  invalidates the whole entry (a half-registered entry would escape revocation
  by static-key set).
- One summary line: `TestKeyRingPreload: <path>: N entry(ies) registered, M rejected`;
  no key material.
- Known limitation (acceptable for test code only): the decoded key copy and
  the parsed property tree are not zeroized after loading.

## Live key removal — `inim.test.keyremove=<path>`

Options considered: a signal handler (ambiguous with several entries, signals
already used by i2pd), a trigger file, a new I2CP message (changes the wire
format). Chosen: **trigger file**.

Conditions:

1. Only under `INIM_TEST_HOOKS`; the config key does not exist in regular builds.
2. Calls only `RemoveKeyRingKey(ident)` — cache eviction and session revocation
   live there (F-1); no duplicated cleanup logic.
3. Runs on the destination's own io_service (1 s `deadline_timer`), no extra thread.
4. The test writes the file atomically (`tmp` + `mv`); the hook reads it whole
   and unlinks it: one file = one trigger.
5. One log line per trigger, no secret:
   `INIM test hook: key removal triggered for <first 8 chars of the blinded ident>, result=<removed|not found>, ecies_sessions=N->M`.
   The session count before/after proves that a live session existed and was
   revoked (`RemoveKeyRingKey`'s own text cannot show that).
6. CI asserts with `nm` that `MaybeLoadTestKeyRing` and
   `MaybeStartTestKeyRingRemove` are absent from the regular build and present
   in the hooks build (`ci-evidence.sh` V6).

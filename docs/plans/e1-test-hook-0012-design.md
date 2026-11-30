# Design note: test-only key-removal hook for E-1 cases 4/5 (patch 0012)

**Status: design proposal -- awaiting reviewer sign-off. Patch NOT written.**

Cases 4 (key revocation after session) and 5 (LS cache eviction) need a live,
in-process `RemoveKeyRingKey` call on the client router. F-8 (control channel)
is not implemented yet, so without a test hook there is no way to remove the key
without restarting the router -- and a restart wipes the LeaseSet cache, making
case 5 ("cache was there, then gone") untestable. Same for case 4's requirement
to terminate the peer's ratchet sessions attached to the removed static keys.

## Proposed design (all under `#ifdef INIM_TEST_HOOKS`, patch 0012)

Options considered:

1. **Signal-based** (SIGUSR1/SIGUSR2 handler). Simple, but ambiguous: only one
   key ring entry in E-1 now -- selection by signal is fragile for multi-contact
   rings later, and i2pd's signal handling is already used (e.g. SIGINT stop).
2. **Trigger file** (e.g. `<datadir>/inim.test.keyremove`). A tiny watcher in
   `I2CPDestination` (existing `ReadinessCheckTimer` cadence, or its own
   1s timer) checks for the file; contents are the blinded ident (base64) of
   the entry to remove. On detection: `RemoveKeyRingKey(ident)`, unlink the
   file, log one line (`TestKeyRingRemove: <b64> removed, cache evicted`).
   Only active when `INIM_TEST_HOOKS` is compiled in AND a new test-only config
   key `inim.test.keyremove` (path) is set in `i2pd.conf` -- zero behaviour
   change otherwise.
3. **I2CP message** (a new type). Invasive to the wire format -- not suitable.

**Recommendation: option 2 (trigger file).** It is the least invasive, works on
the running destination without F-8, its event is unambiguous (file presence +
content), and it composes with the existing `inim.test.keyring` preload knob
(patch 0011 precedent: config-key-gated test hook).

## Behaviour for the two cases

- **case 4** (revocation of established session): run case 1 up to PASS; write
  the blinded ident to the trigger file; wait for the log line; assert that
  ratchet sessions with the removed static keys terminate (log line from
  `RemoveKeyRingKey` path, existing patch 0004 behaviour) and the next
  `SendMessage` returns `NoLeaseSet`.
- **case 5** (cached LS evicted): same trigger; then `HostLookup` again for the
  same b33 -- re-resolution happens (fresh lookup), and before the trigger a
  `FindLeaseSet` cache hit had served the LS. The distinction "old cache entry
  is gone" is verified by the evicted line plus (optionally) the counter in
  `TestKeyRingPreload` style logging.

## Scope guards

- All new code behind `#ifdef INIM_TEST_HOOKS`; absent from production builds
  (checked by existing nm-based CI marker like patch 0011).
- Test-only config key only accepted when `INIM_TEST_HOOKS` is on; otherwise
  ignored and logged once at startup.
- No F-4 wording: the hook is for E-1 test rig only, not an interception API.

Awaiting review sign-off before implementing (per instruction: "Перед написанием
пришли мне короткую заметку о дизайне хука; без моего согласия патч не пиши").
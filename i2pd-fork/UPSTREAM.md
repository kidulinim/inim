# i2pd fork — upstream pin and rebase rules

## Pinned upstream base

- Repository: `https://github.com/PurpleI2P/i2pd`
- Tag: **2.61.0** (owner decision 2026-11-14)
- Commit: **635b013a612ff47278ef02acf8580a28e10e26c5** — the commit the annotated
  `2.61.0` tag points at (tag object `4fef5596f366be4b174a4d090d118e7679707a38`).
  CI clones this exact commit; GitHub archive tarballs are not byte-stable, so
  the pin is by commit, not by archive hash.
- Source-level verification of I2CP option names (Appendix B) and Datagram2/3
  presence (F-9): [docs/verification/i2pd-2.61.0-phase0.md](../docs/verification/i2pd-2.61.0-phase0.md).

## Patch series

Applied in numeric order with `git am` (see [README.md](README.md#patch-series)):

1. `0001` — F-1 key ring, fail-closed policy, revocation of cache and sessions; unit test.
2. `0002` — F-11 I2CP lookup of blinded (b33) destinations; `i2cp.leaseSetPrivKey` refused.
3. `0003` — E-1 test-only hooks (`INIM_TEST_HOOKS`); unit test.
4. `0004` — F-4 inbound allowlist by ECIES-X25519 static key; unit test.
5. `0005` — F-4 test-only allowlist control (`INIM_TEST_HOOKS`).
6. `0006` — F-4 options read by `LeaseSetDestination` (I2CP sessions); unit test.
7. `0007` — F-12 I2CP ingestion of a client-built Encrypted LeaseSet2 (ADR-018); unit test.
8. `0008` — F-8 I2CP and the INIM control channel on Unix sockets (TCP only with `i2cp.tcp`); unit tests.
9. `0009` — F-5 events on the control channel; type-5 publish verification compares the floodfill's copy; unit test.
10. `0010` — E-1 test-only (`INIM_TEST_HOOKS`): the reply path of each `DatabaseLookup`, logged by the floodfill on receipt and by the requester before sending; checked by the E-1 rule self-test and the case-5 positive control.
11. `0011` — E-6 LeaseSet size limits: DatabaseStore messages sized to the LeaseSet (backport
    of upstream `117364a0`, 2026-11-30, in no release yet: 2.61.0, 3.0.0, 3.0.0.1 have the
    bug); `LeaseSet2::VerifySignature` without `buf[-1]`; F-12 refuses an Encrypted LeaseSet2
    over 4040 bytes; unit test.
12. `0012` — F-9 Datagram2/3 over I2CP: sender check for I2CP sessions
    (`inim.requireDatagramSender`), `FindCachedLeaseSet`; backport of upstream
    `de22c170` (I2CP `SendMessage` payload limit, 2026-11-13, master only, in no
    release); unit test.
13. `0013` — hardening: a remote LeaseSet's static key is read only for X25519-based key
    types (`GetRatchetStaticKey`) in `Datagram.cpp`, `Streaming.cpp` and
    `Destination.cpp`; unit test.
14. `0014` — F-7: proxies, SAM, BOB, web console, I2PControl, UPnP not built; no
    shared local destination; address book off; `tunnels.conf` server tunnels only in
    `-DINIM_TEST_HOOKS` images; options for stripped surfaces refused before NetDB; link
    order and `Log::Run` drain fixed; unit test, build check, surface check
    ([f7-surfaces.md](../docs/plans/f7-surfaces.md)). On a rebase, upstream changes to
    the removed files need no merge; changes to `ClientContext.cpp` around the removed
    proxy/SAM/BOB/tunnel code are dropped, not merged.
15. `0015` — F-8 amendment (owner decision 2026-12-11): a start error of I2CP or the
    control channel stops the router (before NetDB for the listen policy and socket
    paths, after the client context otherwise); `UnixSocketPathError`,
    `LocalServersStartError`; unit tests U7, U8.
16. `0016` — F-6 runtime transit policy over the control channel: `transit.get`,
    `transit.set`, `router.subscribe`, `transit` event; `m_AcceptsTunnels`, share and
    transit limit atomic; accepted/declined counters in `TransitTunnels`; unit test
    ([f6-transit-policy.md](../docs/plans/f6-transit-policy.md)). On a rebase, keep the
    two counter lines right after the final `retCode` in both
    `HandleBuildRequestRecords` paths (short and long records).

17. `0017` — I2CP: a LeaseSet update that arrives while the client creates a LeaseSet is
    queued and requested again after the answer
    ([i2cp-ls-update.md](../docs/plans/i2cp-ls-update.md)). **Upstream candidate**: the
    drop is in 2.61.0 and in the current `openssl` branch (2026-12-12); not a security
    issue, can be reported publicly.

18. `0018` — logger: no lost wakeup in `Log::Run`/`Queue`, `Log::Stop ()` joins before
    flushing ([log-stop.md](../docs/plans/log-stop.md)). **Upstream candidate**, not a
    security issue; `Queue::WakeUp ()` now takes the queue mutex — on a rebase check
    that no caller holds it.

19. `0019` — F-10 embedded router: C API `daemon/InimEmbed.h` (`libi2pdembed.a`, not in
    the binary), `i2cp.embedded` (I2CP without a listener, adopted sockets only; I2CPServer
    keeps a work guard) and `inim.control.embedded`; option and config errors throw
    `ParseError` instead of `exit ()` in embedded mode; `-ffile-prefix-map=$(CURDIR)=.` for
    every object; `InimControl.h` includes `boost/asio/deadline_timer.hpp` (Boost 1.89);
    unit test ([f10-embedded-android.md](../docs/plans/f10-embedded-android.md)). With it
    `scripts/build-android.sh` (libinim_i2pd.so) and `scripts/f10-repro-check.sh`. On a
    rebase: `Daemon_Singleton::init`/`start` are the embedded router's path too, so an
    upstream change there reaches the library; new `exit ()` calls in `Config.cpp` need
    the `SetEmbedded` branch. The prefix map is a possible small upstream change.
20. `0020` — Appendix B: options an I2CP session must set ([README.md](README.md)).
21. `0021` — F-4 both ways ([README.md](README.md)).
22. `0022` — pinned remote keys, `outbound_refused` ([README.md](README.md)).
23. `0023` — ECIES-X25519: a New Session is taken once (ephemeral key) and only if it is
    recent (DateTime block), as the specification requires; upstream has neither check
    (below). For i2pd-hardened too.
24. `0024` — ECIES-X25519: a New Session Reply is answered, an unanswered session is kept
    150 s (corrected by `0025`); a revocation ends every session of the peer, the allowlist is checked on every
    message; a session's end removes only itself; `keyring.remove` of a key still on the
    allowlist detaches the session (`Detach ()`) instead of ending it.
25. `0025` — ECIES-X25519: an unanswered session is sent over for 15 s and received over for
    180 s. On a rebase: if upstream changes `ECIESX25519_RESTART_TIMEOUT` (120 s),
    `ECIESX25519_PREVIOUS_TAGSET_EXPIRATION_TIMEOUT` (180 s) must stay above it.

Each patch builds on its own on top of the previous ones and is covered by a
test. Next: E-3…E-10 per the Phase 1 plan.

Already fixed upstream after 2.61.0, met by F-9
([f9-datagrams.md](../docs/plans/f9-datagrams.md) §1.3):

- 2.61.0's `DatagramDestination` signs and verifies Datagram2 over the sender's
  own hash; the specification signs the target's hash. Fixed in 3.0.0
  (`3d14e955`, `f58f9e28`, `88000140`); not on the INIM path, not backported.
- `I2CPDestination::SendMsgTo` / `SendMsg` copied a `SendMessage` payload of up
  to 65 535 bytes into a 62 708-byte I2NP buffer. Fixed in master
  (`de22c170`, in no release); backported in `0012`.

Upstream-relevant findings, not reported upstream yet:

- `0013`: the `Datagram.cpp` and `Streaming.cpp` reads it changes are in upstream
  master too (`Destination.cpp`: seen in 2.61.0, master not checked). To be
  reported privately to the maintainer; details here after upstream has a fix.

- `LocalEncryptedLeaseSet2 (identity, buf, len)` (I2CP) leaves `m_StoreHash`
  indeterminate when the inner layer cannot be read, and `LeaseSet2::ReadFromBufferEncrypted`
  reads an uninitialised `innerInput` when no client cookie matches. Both are
  fixed in `0007`.
- Publish verification of an Encrypted LeaseSet2 compares the router's own copy
  with itself (`Destination.cpp`, publishing-verification branch), so any
  answer under the store hash counts as verified. Fix planned with F-5.
- `LeaseSet2::VerifySignature` writes the store type into `buf[-1]` and restores it. On the
  I2CP path buf is the start of a heap allocation (`ls.GetBuffer ()`), so every Encrypted
  LeaseSet2 from an I2CP client reads and writes one byte before it (AddressSanitizer;
  a crash with memory tagging or a guard page). Still in upstream master. Fixed in `0011`
  ([e6-results.md](../docs/plans/e6-results.md)).
- `Log::Run` leaves its loop when `Stop ()` clears `m_IsRunning` and does not drain
  the queue, so a line appended just before `Stop ()` can be lost (also when the
  thread has not run `Reopen ()` yet). Seen with F-7's refusal line (3 of 8 lost in
  one run; 20 of 20 lost in the unit test's L1 without the fix). Fixed in `0014`
  (drain after the loop); a one-line upstream candidate.
- `ThrowFatal` does nothing on Linux (no throw function set; only the Win32 and Haiku
  daemons set one), so a "fatal" start error of I2CP, SAM, BOB, tunnels or the web
  console logs and the router keeps running without that service
  ([f7-surfaces.md §4](../docs/plans/f7-surfaces.md)). F-7 (`0014`) and the F-8
  start errors (`0015`) stop the router from `Daemon_Singleton::start` instead.
- `Log::Stop ()` can hang forever: `Log::Run` checks `m_IsRunning` and then waits on
  the queue without a condition, and `Queue::WakeUp ()` notifies without the queue
  mutex, so a stop in between is lost; `Stop ()` also flushes the stream while the
  logging thread may write to it or reopen it. Rare in a long-running router, frequent
  when the logger stops right after starting. Fixed in `0018`.
- `I2CPDestination::PostCreateNewLeaseSet` drops every LeaseSet update that arrives
  while the client is creating a LeaseSet (`I2CP: LeaseSet is being created`) and never
  asks again: the LeaseSet keeps the leases of the first request (often one) until the
  next tunnel event, up to 10 minutes. Fixed in `0017` (queued, requested after the
  answer); the same few lines would fix upstream.
- Data races on the transit settings: `RouterContext::m_AcceptsTunnels` is a plain
  `bool` written by the SIGINT handler (graceful shutdown) and read by the transit
  thread for every build request record; `m_ShareRatio` and
  `Tunnels::m_MaxNumTransitTunnels` were changed at run time by the web console and
  I2PControl while the transit thread read them; `TransitTunnels::GetNumTransitTunnels`
  returns `std::list::size ()` of a list only the transit thread changes, called from the
  daemon's shutdown loop and the congestion code. Harmless in practice on x86, undefined
  behaviour by the standard. Fixed in `0016` (atomics, an atomic copy of the size); a small
  upstream candidate.
- An ECIES-X25519 New Session is taken as often as it comes, whatever its age: neither
  the DateTime block nor the ephemeral key is checked, which the specification requires
  (Java I2P does both). Whoever saw one on its way can replay it without a key: its
  message is delivered again, and a session older than 120 s is replaced by one the
  sender no longer knows. Still in master (`fbae70ef`, 2026-12-20). Fixed in `0023`.
- A New Session Reply is never answered when there is nothing to send (the specification
  requires a response), and its sender forgets the session after 15 s while the other
  side uses it for up to 120 s: after a pause messages are lost for up to two minutes.
  Fixed in `0024` and `0025`. To keep sending over it for longer is no fix: the other side
  has tags for 12 replies only.
- The `i2pd` link order (`libi2pd.a` before `libi2pdclient.a`) resolves only because
  the web console pulls Destination and Streaming in first. Not a bug upstream (the
  console is always built there); `0014` links the client library first.

## Rules (F-10)

- A patch is done when its behaviour is implemented, built and covered by a
  test, and CI is green with valid evidence on that commit (validators V1–V8,
  see [README.md](README.md#ci-and-evidence)).
- Patches apply with `git am`, in order, without fuzz.
- An upstream upgrade is one dedicated change: new pin here and in
  `scripts/apply-patches.sh`, regenerated patches, §15 compatibility tests green,
  and a note on what changed upstream in the code our patches touch.

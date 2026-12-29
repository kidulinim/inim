# i2pd fork — base and rebase rules

## Pinned base

- Repository: `https://github.com/kidulinim/i2pd-hardened`, the project's own
  public build of i2pd
- Tag: **3.0.0.1-hardened3**, since 2026-12-29 (before: `3.0.0.1-hardened2`,
  `a9e389b9`, owner decision 2026-12-24; before that upstream 2.61.0, `635b013a`,
  owner decision 2026-11-14)
- Commit: **1c416e1e5cb857eedc9f899d42deb95b06148fe9** — the commit the annotated
  tag points at (tag object `d28659435b240efb9f595edbf0e514a6538e4fbc`). CI clones
  this exact commit; GitHub archive tarballs are not byte-stable, so the pin is
  by commit, not by archive hash.
- Upstream release under it: `PurpleI2P/i2pd` **3.0.0.1**,
  `56958857c9f00b1de2cbbe55dd3a853310e608be`; on it 88 commits: 57 of upstream's
  branch `openssl` picked one by one (looked through up to `b8abc5a5`, 2026-12-28) and
  31 of the project. Its `HARDENED.md` lists every one.
- Why this base, what became of the patches and what changed in the code they
  touch: [i2pd-base-3.0.0.1.md](../docs/plans/i2pd-base-3.0.0.1.md). I2CP option
  names (Appendix B) and Datagram2/3 (F-9) in its sources:
  [i2pd-3.0.0.1-base.md](../docs/verification/i2pd-3.0.0.1-base.md).

## Patch series

Applied in numeric order with `git am` (see [README.md](README.md#patch-series)).
A patch keeps its number for good; a missing number is in the base (below).

- `0001` — F-1 key ring, fail-closed policy, revocation of cache and sessions; unit test.
- `0002` — F-11 I2CP lookup of blinded (b33) destinations; `i2cp.leaseSetPrivKey` refused.
- `0003` — E-1 test-only hooks (`INIM_TEST_HOOKS`); unit test. `Makefile.linux`:
  `NEEDED_CXXFLAGS` of the command line does not replace the language standard.
- `0004` — F-4 inbound allowlist by ECIES-X25519 static key; unit test.
- `0005` — F-4 test-only allowlist control (`INIM_TEST_HOOKS`).
- `0006` — F-4 options read by `LeaseSetDestination` (I2CP sessions); unit test.
- `0007` — F-12 I2CP ingestion of a client-built Encrypted LeaseSet2 (ADR-018); unit test.
- `0008` — F-8 I2CP and the INIM control channel on Unix sockets (TCP only with `i2cp.tcp`); unit tests.
- `0009` — F-5 events on the control channel; type-5 publish verification compares the
  floodfill's copy; unit test.
- `0010` — E-1 test-only (`INIM_TEST_HOOKS`): the reply path of each `DatabaseLookup`,
  logged by the floodfill on receipt and by the requester before sending; checked by the
  E-1 rule self-test and the case-5 positive control.
- `0011` — E-6: F-12 refuses an Encrypted LeaseSet2 over 4040 bytes; unit test.
- `0012` — F-9 Datagram2/3 over I2CP: sender check for I2CP sessions
  (`inim.requireDatagramSender`), `FindCachedLeaseSet`; unit test.
- `0014` — F-7: proxies, SAM, BOB, torrents, web console, I2PControl, UPnP not built; no
  shared local destination; address book off; `tunnels.conf` server tunnels only in
  `-DINIM_TEST_HOOKS` images; options for stripped surfaces refused before NetDB; link
  order fixed; unit test, build check, surface check
  ([f7-surfaces.md](../docs/plans/f7-surfaces.md)). On a rebase, upstream changes to
  the removed files need no merge; changes to `ClientContext.cpp` around the removed
  proxy/SAM/BOB/torrents/tunnel code are dropped, not merged. **A new surface upstream
  must be added here**: look for new files in `libi2pd_client` and `daemon`, new
  `*.enabled` options in `Config.cpp` and new section types in `ClientContext.cpp`
  (3.0 brought the torrents client this way, on by default).
- `0015` — F-8 amendment (owner decision 2026-12-11): a start error of I2CP or the
  control channel stops the router (before NetDB for the listen policy and socket
  paths, after the client context otherwise); `UnixSocketPathError`,
  `LocalServersStartError`; unit tests U7, U8.
- `0016` — F-6 runtime transit policy over the control channel: `transit.get`,
  `transit.set`, `router.subscribe`, `transit` event; accepted/declined counters in
  `TransitTunnels`; unit test
  ([f6-transit-policy.md](../docs/plans/f6-transit-policy.md)). On a rebase, keep the
  two counter lines right after the final `retCode` in both
  `HandleBuildRequestRecords` paths (short and long records).
- `0019` — F-10 embedded router: C API `daemon/InimEmbed.h` (`libi2pdembed.a`, not in
  the binary), `i2cp.embedded` (I2CP without a listener, adopted sockets only; I2CPServer
  keeps a work guard) and `inim.control.embedded`; option and config errors throw
  `ParseError` instead of `exit ()` in embedded mode; `-ffile-prefix-map=$(CURDIR)=.` for
  every object; `InimControl.h` includes `boost/asio/deadline_timer.hpp` (Boost 1.89);
  unit test ([f10-embedded-android.md](../docs/plans/f10-embedded-android.md)). With it
  `scripts/build-android.sh` (libinim_i2pd.so) and `scripts/f10-repro-check.sh`. On a
  rebase: `Daemon_Singleton::init`/`start` are the embedded router's path too, so an
  upstream change there reaches the library; new `exit ()` calls in `Config.cpp` need
  the `SetEmbedded` branch. The prefix map is a possible small upstream change.
- `0020` — Appendix B: options an I2CP session must set ([README.md](README.md)).
- `0021` — F-4 both ways ([README.md](README.md)). On a rebase: every place that takes a
  session from `GetRoutingSession` must bear none (`Datagram.cpp`, `Streaming.cpp`,
  `I2CP.cpp`, `Destination.cpp`).
- `0022` — pinned remote keys, `outbound_refused` ([README.md](README.md)).
- `0024` — F-1, F-4: a revocation ends every session of the peer, the allowlist is
  checked on every message, `keyring.remove` of a key still on the allowlist detaches the
  session instead of ending it. On a rebase: if upstream changes
  `ECIESX25519_RESTART_TIMEOUT` (120 s), `ECIESX25519_PREVIOUS_TAGSET_EXPIRATION_TIMEOUT`
  (180 s) must stay above it.
- `0026` — an INIM session looks up by no identity hash at all, and the key a blinded
  destination is asked for by goes with its entry in the key ring; unit test
  ([f13-netdb.md](../docs/plans/f13-netdb.md) §4). Its other half is in the base.
- `0029` — F-13: `netdb.put`, `netdb.get` (`libi2pd_client/InimNetDb.*`), the
  implementation a RouterInfo's address costs tell, tunnel pools for one short use; unit
  test, stand mode `nd1` (§1 … §3). On a rebase: the address costs in `RouterInfo.h`
  (`COST_*`) and Java I2P's (NTCP2 10, SSU2 5) must stay apart; `Tunnel::Build` hands the
  key of a build answer to the local destination of the pool the answer comes through.
- `0031` — F-14: a hidden router; unit test, stand mode `hr1`
  ([f14-hidden-router.md](../docs/plans/f14-hidden-router.md)). `trust.hidden` alone, before
  the router has an identity. On a rebase: every new place that opens a session or
  chooses a neighbour asks `RouterContext::IsDirectPeerAllowed`; every new writer of the
  RouterInfo's addresses or caps returns early when hidden.
- `0035` — six first routers for a hidden router (`libi2pd/FirstRouters.*`), and
  `network.changed`; unit tests, rows 8 and 9 of `hr1`
  ([network-changed.md](../docs/plans/network-changed.md)). `Transports::Pause` ends the
  servers silently and `Start` makes new ones: on a rebase see what else
  `Transports::Stop` or the servers' `Stop` do, and whether a new thread holds sessions.
- `0037` — a message nobody answers goes another way (I2CP), silent inbound tunnels of a
  hidden router, the LeaseSet after a move; unit test
  ([silent-path.md](../docs/plans/silent-path.md)). On a rebase: every place in
  `TunnelPool` that counts or gives out inbound tunnels leaves out silent ones. The
  constants fit a client that sends rarely and waits for an answer to everything, so its
  first part is INIM's and not one for i2pd-hardened.
- `0042` — what tunnels of a real network do to a message, test-only (`INIM_TEST_HOOKS`);
  unit test. Not for upstream. On a rebase: every tunnel message has to pass
  `TunnelGateway::SendBuffer`, and an NTCP2 frame counts as sent in
  `NTCP2Session::HandleNextFrameSent` alone.
- `0043` — an NTCP2 handshake that is over does not keep others from its address out; unit
  test. The fault is in upstream's 3.0.0.1 and in its branch `openssl` of 2026-12-28; belongs
  in i2pd-hardened.

Each patch builds on its own on top of the previous ones and is covered by a
test.

## In the base

Corrections the fork carried and the base has now. Their unit tests still run in the
fork's CI. Where INIM's rules ask for more, a patch changes the base's test:
`test-ratchet-sync`, `test-new-session-replay` (`0024`), `test-leaseset-request` (`0001`),
`test-i2cp-session-id` (`0020`), `test-tunnel-build-path` (`0029`), `test-leaseset-publish`
(`0035`). `test-bob-stop` goes with BOB (`0014`).

| Was | What | From |
|---|---|---|
| `0011`, two parts | DatabaseStore messages sized to the LeaseSet | upstream `117364a0` |
| | `LeaseSet2::VerifySignature` without writing before the buffer | i2pd-hardened |
| `0012`, one part | the payload limit of I2CP `SendMessage` | upstream `de22c170` |
| `0013` | a remote LeaseSet's static key is read only for X25519-based key types | i2pd-hardened |
| `0007`, one part | no uninitialised inner-layer key, no indeterminate store hash | i2pd-hardened |
| `0014`, one part; `0018` | the logger: no lost wakeup, no racing flush, no lost last lines | i2pd-hardened |
| `0016`, one part | the transit settings other threads change are atomics | i2pd-hardened |
| `0017` | I2CP: a LeaseSet update that comes while the client creates one is queued | i2pd-hardened |
| `0023` | an ECIES-X25519 New Session is taken once and only if it is recent | i2pd-hardened |
| `0024`, `0025`, in part | a New Session Reply is answered; an unanswered session is sent over for 15 s and received over for 180 s; the end of a session removes only itself | i2pd-hardened |
| `0026`, one part | a destination behind an Encrypted LeaseSet2 is never asked for by its identity hash | hardened3 |
| `0027` | a destination's first tunnels are built through exploratory ones | hardened3 |
| `0028` | nothing that has arrived waits for the next message | hardened3 |
| `0030` | a LeaseSet request with no floodfill left fails, the router goes on | hardened3 |
| `0032` | a RouterInfo given to a peer is of now, also after hours of sleep | hardened3 |
| `0033` | a destination's next LeaseSet is there before floodfills drop the one before | hardened3 |
| `0034` | a LeaseSet is published as soon as it can be | hardened3 |
| `0035`, one part | the NTCP2 server's thread ends before the sessions it uses | hardened3 |
| `0036` | every I2CP session has an id of its own | hardened3 |
| `0038`, `0039`, `0040` | every New Session Reply has a key of its own; the key of a tagset's first message is kept; a session is received over for as long as the peer uses it | hardened3 |
| `0041` | the I2CP server's thread stops before its sessions are closed | hardened3 |

hardened3 is i2pd-hardened 3.0.0.1-hardened3, the rest was in the one before. Whether
upstream has corrected those marked i2pd-hardened or hardened3 itself is kept up in that
repository (`HARDENED.md`; none of them up to `b8abc5a5`, 2026-12-28).

Findings that are not corrected in the base, because only the fork needs it:

- Publish verification of an Encrypted LeaseSet2 compares the router's own copy
  with itself, so any answer under the store hash counts as verified. Corrected in `0009`.
- `ThrowFatal` does nothing on Linux (no throw function set), so a "fatal" start error of
  I2CP and other services logs and the router keeps running without that service
  ([f7-surfaces.md §4](../docs/plans/f7-surfaces.md)). F-7 (`0014`) and the F-8 start
  errors (`0015`) stop the router from `Daemon_Singleton::start` instead.
- The `i2pd` link order (`libi2pd.a` before `libi2pdclient.a`) resolves only because
  the web console pulls Destination and Streaming in first. `0014` links the client
  library first.

## Rules (F-10)

- A patch is done when its behaviour is implemented, built and covered by a
  test, and CI is green with valid evidence on that commit (validators V1–V8,
  see [README.md](README.md#ci-and-evidence)).
- Patches apply with `git am`, in order, without fuzz.
- An upgrade of the base is one dedicated change: new pin here, in
  `scripts/apply-patches.sh` and in both workflows, regenerated patches with their
  numbers kept, §15 compatibility tests green, and a note on what changed in the code
  our patches touch.
- A correction every i2pd user needs goes into i2pd-hardened first and reaches the
  fork with its next tag; only INIM's own rules stay patches here.

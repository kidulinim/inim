# F-7 — Strip unused surfaces

Spec v0.11: Appendix A F-7 ("Strip everything not needed: proxies, SAM/BOB,
address-book subscriptions, web console beyond a local diagnostic socket,
tunnels.conf defaults — only INIM traffic"), §3 hard rules ("the router is
configured with nothing but INIM's own Destination"), §7.8 ("disable
address-book subscriptions and every feature unrelated to INIM's Destination
(F-7) and verify by traffic audit (E-9)"). Register: AC-P1-F07.
Fork patch `0014`. Criteria: [`f7-test-matrix.md`](f7-test-matrix.md);
results: [`f7-results.md`](f7-results.md).

## 1. What the pinned base starts

Measured on the `0001–0013` regular image with stock defaults, offline
(netid 77, no reseed, no peers; `f7-surface-check.py` run against it):

| Surface | Stock default | Seen offline |
|---|---|---|
| HTTP proxy | on | TCP 4444 |
| SOCKS proxy | on | TCP 4447 |
| SAM | on | TCP 7656, UDP 7655 |
| Web console | on | TCP 7070 |
| BOB, I2PControl | off | (port 2827, 7650 when on) |
| UPnP | off; not compiled (`USE_UPNP=no`) | — |
| Address book | on | `addressbook/` in the data dir; subscriptions to `reg.i2p` and others once peers exist |
| Shared local destination | always | an ElGamal destination with its own tunnel pools; two local destinations stopped at shutdown |
| `tunnels.conf` | read from the data dir | client/server/proxy/UDP tunnels |

None of this is INIM's. INIM talks to the router only over I2CP and the
control channel (F-8), both on Unix sockets.

i2pd 3.0 (the base since 2026-12-24) adds one more: the torrents client
(`libi2pd_client/Torrents*`: trackers, DHT, an RPC server on TCP), built by
default, started by a `torrents` section of `tunnels.conf`. It is not built
either: `TORRENTS=yes` and CMake `WITH_TORRENTS` are refused, the section type
is refused like the others.

## 2. Change (patch `0014`)

### 2.1 Not built

`filelist.mk` and `build/CMakeLists.txt` leave out `libi2pd_client/HTTPProxy,
SOCKS, SAM, BOB, UDPTunnel, MatchedDestination` and `daemon/HTTPServer,
I2PControl, I2PControlHandlers, UPnP`. `ClientContext` and `Daemon` no longer
refer to them. `make USE_UPNP=yes` and CMake `WITH_UPNP=ON` stop with
`INIM fork F-7: UPnP is not available in this fork`.

Code that is not built cannot be switched on by a config mistake and cannot
carry a parser bug into the router. It also leaves the series smaller: the
patch removes more lines than it adds.

### 2.2 No shared local destination

`ClientContext::Start` no longer creates it. `GetSharedLocalDestination ()`
returns `nullptr` (the address book code that asks for it runs only with
`addressbook.enabled`, which is refused, and handles `nullptr`). An I2CP
`HostLookup` before `CreateSession` gets a null `HostReply`; INIM always
looks up on its session (F-11 never used the shared destination).

### 2.3 Address book

The class stays: I2CP `HostLookup` parses b32 and b33 names through it.
`addressbook.enabled` defaults to false and is refused when true, so there is
no storage, no `hosts.txt`, no subscription download and no lookup. Removing
the subscription code from `AddressBook.cpp` would mean editing upstream code
that cannot run here; the refusal and the tests are the guarantee.

### 2.4 `tunnels.conf`

Spec §7.8: "`tunnels.conf` is for development only". The regular image has no
tunnels code at all (`I2PTunnel`, `I2PService` not built, `ReadTunnels`
compiled out); `tunconf` or `tunnelsdir` set → refused; a `tunnels.conf` in
the data dir is ignored with a warning.

The test-hook image (`-DINIM_TEST_HOOKS`) keeps **server** tunnels: E-1 and
F-4 stand modes run srv's Destination as `[e1srv] type = server`, and their
evidence of record was made that way. Client, SOCKS, HTTP-proxy and UDP
sections and `keys = shareddest` are not created there either (one F-7 error
line each). The client tunnel classes are compiled into that image as part of
`I2PTunnel.cpp`, but no configuration reaches them.

### 2.5 Refusal

An option that asks for a stripped surface stops the router in
`Daemon_Singleton::start`, before NetDB and transports, with exit status 1 and
one line on stderr and in the log:

`INIM fork F-7: this router does not have the surfaces these options ask for: <list>; remove them or set them to false`

Checked options: `httpproxy.enabled`, `socksproxy.enabled`, `sam.enabled`,
`bob.enabled`, `http.enabled`, `i2pcontrol.enabled`, `upnp.enabled`,
`addressbook.enabled`; in the regular image also `tunconf` and `tunnelsdir`.
The options stay registered with default false, so a config that sets them to
false (the stand's, a core-generated one) still parses. The check is
`i2p::client::StrippedSurfacesError` in `libi2pd_client/InimSurfaces.{h,cpp}`,
a pure function with a config-backed wrapper.

Why not `ThrowFatal`: on Linux it does nothing (no throw function is set;
only the Win32 and Haiku daemons set one), so a refusal written that way logs
and the router keeps running. See §4.

### 2.6 Two fixes the change needs

- **Link order.** `i2pd` linked `libi2pd.a` before `libi2pdclient.a`; it
  worked because `HTTPServer.o` pulled Destination and Streaming in first.
  Without the console the client library's references stay unresolved. The
  Makefile and CMake now link the client library first.
- **Log lines lost at stop.** `Log::Run` left its loop without draining the
  queue, so a line appended just before `Logger().Stop ()` could be lost —
  in a first local run 3 of 8 refusal lines never reached the log file. It
  now drains after the loop. An upstream bug (UPSTREAM.md).

### 2.7 Not changed

- The router's own traffic: NTCP2/SSU2, exploratory tunnels, transit, NetDB,
  reseed (§7.8 allows reseed over the clearnet, a local bundle or a proxy;
  `reseed.proxy` stays). NTP stays off by default (`nettime.enabled`), it is
  router time sync, not a client surface; E-9 audits it.
- The web console is not replaced. The "local diagnostic socket" of F-7 is
  the INIM control channel (F-8, Unix socket) with its events (F-5); a
  console on a Unix socket would be a separate item if the owner wants one.
- `win32/`, `android/`, `qt/` entry points still name the removed classes;
  they are not built by INIM. F-10 (Android JNI target) builds its own entry.

## 3. How it is verified

1. `tests/test-stripped-surfaces` (both images): policy function, defaults
   and refusal through real option parsing (child processes), tunnels.conf
   per image, no shared destination, address book safe without it, a line
   logged right before `Logger().Stop ()` reaches the file.
2. `i2pd-fork/scripts/f7-build-check.sh` (both images, in CI): archive
   members of `libi2pdclient.a`, objects in `obj/daemon`, symbols in `i2pd`,
   `make USE_UPNP=yes` refused. The binary alone cannot show a source that is
   back in the build — static linking drops objects nothing references — so
   the archive and the object directory are checked.
3. `i2pd-fork/scripts/f7-surface-check.py` (both images, in CI): the router
   started offline; listening sockets of the process from `/proc`; I2CP and
   the control channel answer; no surface in the log or the data dir; no
   local destination at shutdown; every refusal; tunnels.conf per image.
4. The 25 e1 stand modes (test-hook image) as regression: the shared
   destination's tunnel pools are gone from every stand router.
5. E-9 (traffic audit, next) checks the wire.

## 4. Finding outside F-7: F-8 refusals did not stop the router

`ClientContext::Start` reported F-8 start errors (I2CP enabled with neither
`i2cp.unixsocket` nor `i2cp.tcp`; a socket path that is not a socket or that
another process answers on; the same for the control channel) only with
`ThrowFatal`, a no-op on Linux. Measured on the regular image: the router
logged `Clients: I2CP is enabled without i2cp.unixsocket; …` at critical
level and kept running **without I2CP**; with a regular file at the socket
path the same. ADR-008, `f8-control-channel.md` and the fork README said the
router stops.

Owner decision 2026-12-11: such errors stop the router. Implemented in patch
`0015` (the next commit; ADR-008, `f8-control-channel.md`).

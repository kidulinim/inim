# F-7 test matrix — strip unused surfaces

Design: [`f7-surfaces.md`](f7-surfaces.md). Criteria are fixed before the
first CI run and not revised after it. Every level runs in the regular and the
`-DINIM_TEST_HOOKS` image unless a row says otherwise.

**AC-P1-F07 is COMPLETE when** one CI run of record on the commit in `main`
has: V1–V8 ok (V2 now includes `test-stripped-surfaces` and both surface
checks, V6 both F-7 build markers), all rows below OK in `build.log`, and the
25 e1 stand modes PASS with their criteria unchanged.

## Level 1 — unit test `tests/test-stripped-surfaces`

No network. Options through real parsing run in a child process each (fresh
global option state).

| # | Check |
|---|---|
| P1 | The refused boolean options are exactly the eight F-7 names (`httpproxy`, `socksproxy`, `sam`, `bob`, `http`, `i2pcontrol`, `upnp`, `addressbook` `.enabled`); two tunnels.conf options |
| P2 | Nothing asked for, or all eight set to false → no error, in both images |
| P3 | Each option alone → error with `INIM fork F-7` and that name, no other name; refused in test-hook builds too |
| P4 | All eight at once → all named |
| P5 | `tunconf` / `tunnelsdir` set → refused where tunnels are not built, accepted where they are |
| P6 | `TunnelsConfBuilt ()` is true exactly in `INIM_TEST_HOOKS` builds |
| C1 | Shipped defaults (no option) → no error; stand-style config (`= false`) → no error |
| C2 | `--sam.enabled=true` → refused, named; `--http.enabled=true --addressbook.enabled=true` → both named |
| C3 | `--tunconf=…` → refused in the regular image, accepted in the test-hook image |
| D1 | `GetSharedLocalDestination ()` is null |
| A1 | Address book without a shared destination: `example.i2p` → no address, a b32 name → its hash |
| L1 | A line logged right before `Logger().Stop ()` is in the log file, 20 of 20 starts |

## Level 2 — build check `i2pd-fork/scripts/f7-build-check.sh`

Inside the i2pd tree after `make`. Last line is the V6 marker.

| # | Check |
|---|---|
| N1 | `libi2pdclient.a` has no member `HTTPProxy.o`, `SOCKS.o`, `SAM.o`, `BOB.o`, `UDPTunnel.o`, `MatchedDestination.o`, and since the base 3.0.0.1 (2026-12-24) `Torrents.o`, `TorrentsDHT.o`, `TorrentsRPC.o`, `TorrentsTunnel.o`; `I2PTunnel.o`, `I2PService.o` absent in the regular image and present in the test-hook image; `InimSurfaces.o` present (control) |
| N2 | `obj/daemon` has no `HTTPServer.o`, `I2PControl.o`, `I2PControlHandlers.o`, `UPnP.o`; `Daemon.o` present (control) |
| N3 | `i2pd` has no symbol of `SAMBridge`, `BOBCommandChannel`, `i2p::proxy::`, `i2p::http::HTTPServer`, `I2PControlService`, `I2PUDPClientTunnel`, `I2PUDPServerTunnel`, `MatchedTunnelDestination`, `CreateNewSharedLocalDestination`, `i2p::transport::UPnP::`, `i2p::torrents::` (since 2026-12-24); regular image: also none of `I2PServerTunnel`, `I2PClientTunnel`, `ClientContext::ReadTunnels`; test-hook image: `I2PServerTunnel` present (control); `StrippedSurfacesError` linked (control) |
| N4 | `make -n USE_UPNP=yes` stops with `INIM fork F-7: UPnP is not available`; `make -n TORRENTS=yes` with `INIM fork F-7: the torrents client is not available` (since 2026-12-24) |

## Level 3 — surface check `i2pd-fork/scripts/f7-surface-check.py`

The real binary, offline: netid 77, `host = 127.0.0.1`, no reseed URLs,
`reseed.threshold = 0`, SSU2 off, I2CP and the control channel on Unix
sockets, `loglevel = debug`, each start in a fresh temp dir. Sockets come from
`/proc/<pid>/fd` and `/proc/<pid>/net/*` (no `ss` needed). The same script
also runs rows D1–D8 of the F-8 amendment (patch `0015`,
[`f8-test-matrix.md`](f8-test-matrix.md)).

| # | Check |
|---|---|
| A1 | The router starts and creates both Unix sockets |
| A2 | TCP listeners = the NTCP2 port only; no UDP socket; Unix listeners = exactly I2CP and the control channel |
| A3 | None of 4444, 4447, 7656, 2827, 7070, 7650, 7654 listening |
| A4 | I2CP answers `GetDate` with `SetDate` on the Unix socket |
| A5 | The control channel answers `hello` |
| A6 | Log has `Clients: Starting I2CP on unix socket`; none of: `Starting HTTP Proxy`, `Starting SOCKS Proxy`, `Starting SAM bridge`, `Starting BOB`, `Starting Webconsole`, `Starting I2PControl`, `Addressbook:`, `SharedLocalDestination`, `Stopping UDP Tunnels` |
| A7 | No `addressbook/` and no `hosts.txt` in the data dir |
| A8 | After SIGTERM the shutdown reaches `Stopping Destinations` and stops **no** local destination (stock: two) |
| B | For each of the eight options set to true: exit status ≠ 0 within 20 s; stderr has `INIM fork F-7` and the name; the log has the F-7 line; neither `Starting NetDB` nor `Starting Transports` in the log |
| C1, C2 | Regular image: `--tunconf=…`, `--tunnelsdir=…` refused as in B |
| C3 | Regular image: a `tunnels.conf` (server, client, SOCKS, HTTP proxy, UDP, `keys = shareddest`) in the data dir → router starts, no tunnel port listening, log says it is ignored, no tunnel created |
| C4 | Test-hook image: the same file as `--tunconf` → exactly one server tunnel created; client, SOCKS, HTTP-proxy, UDP and (since 2026-12-24) torrents sections and `shareddest` each refused with the F-7 line; none of their ports listening; shutdown stops exactly one destination |

## Level 4 — regression: e1 stand, 25 modes

Unchanged modes and criteria (E-1, F-4, ADR-018, F-8, F-5, E-2, E-4, E-6,
F-9). What changes for them: no stand router has a shared local destination,
so its tunnel pools no longer exist. `e1-stand.sh` keeps `httpproxy.enabled =
false` and the like (the options are still registered).

## Mutations (local, before the first run)

Each applied alone to the regular image; at least one level must turn red.

| # | Mutation | Expected red |
|---|---|---|
| M1 | Daemon refusal disabled | Level 3 B |
| M2 | `sam.enabled` dropped from the refused list | P1, Level 3 B |
| M3 | `httpproxy.enabled` default back to true | C1, Level 3 A1 |
| M4 | An extra local destination created at start (as the shared one was) | Level 3 A8 |
| M5 | Drain in `Log::Run` removed | L1 |
| M6 | `TunnelsConfBuilt ()` true in regular builds | P6, Level 3 C1/C2 |
| M7 | `SAM.cpp` back in `filelist.mk` | N1 only (the binary and the runtime stay green: nothing references SAM) |

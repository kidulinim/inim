# Phase 4 WP5a — the router under `inimd`

Spec §7.8 (minimal generated configuration, reseed default / local bundle /
proxy, every surface unrelated to INIM's Destinations off), §7.7 (transit
defaults), §9.4 (one owner process per profile), ADR-008 (desktop and
headless: the fork's router as a child process; I2CP and the control channel
on Unix sockets, F-8). Code: `crates/inimd/src/router.rs`. Criteria:
[p4-test-matrix.md](p4-test-matrix.md), WP5 patch 5a. WP5b (the node and the
transport inside `inimd`, the CLI commands) builds on this.

## 1. What `inimd` does

| When | What |
|---|---|
| start | checks the router options (`--router`, `--router-certs`, `--reseed-file`, `--reseed-proxy`, `--test-net`, `--router-loglevel`, `--router-log`); a wrong one stops `inimd` with status 1 (a missing file) or 2 (a wrong combination) before it takes the profile |
| `--router-hidden` (F-14, for a phone; also `INIM_ROUTER_HIDDEN`) | the router tells the network nothing about itself and relays nothing ([f14-hidden-router.md](f14-hidden-router.md)); needs `--router` |
| profile initialized (at start, or after `initialize`) | starts the router; an **uninitialized profile starts no router**, so nothing reaches the network before `initialize` |
| every router start | stops a router an earlier `inimd` of this profile left running (§4), writes `router/i2pd.conf` (0600), runs `<router> --conf=… --datadir=…` in its own process group with an empty environment, stdin `/dev/null`, stdout and stderr read by `inimd` |
| starting | probes every 250 ms: both sockets exist and the control channel answers `hello` and `transit.get` → **ready** |
| ready | `transit.get` every 30 s (20 s limit for connect, `hello` and the request); three failed checks in a row → SIGKILL and restart |
| the router exits or is killed | restart after 1, 2, 4, 8, 16, 32, then 60 s; after 300 s ready the next wait is 1 s again |
| `inimd` stops (`shutdown`, SIGTERM, SIGINT) | SIGTERM to the router, SIGKILL after 10 s, then the profile is locked |
| `lock` / `unlock` | nothing: the router runs while the profile is initialized (§3) |

`info.transport` is the router's state (`waiting_for_initialize`,
`starting`, `ready`, `restarting`, `stopping`, `stopped`; without
`--router`: `not_configured`) with its pid, network, reseed kind, `hello`
(implementation and version), restarts, the last exit and — for a start that
failed — the router's own reason (its last `INIM fork …` line), the transit
state it reads back and, while it starts, its last output line. Since F-14 also
`hidden`, `routers` (`known`, `reachable`, `connected`) and, from a minute after
the start without any connection, `problem`: `no_routers`, `no_neighbours` (a
hidden router knows none it may connect to), `not_connected`.
`info.transit.applied` is true when the router reads back the policy shown.

## 2. The configuration

Written at every start; the same options give the same text (unit row RU1).

| Lines | Why |
|---|---|
| `log = stdout`, `loglevel = error` | the output goes to `inimd`, which keeps the last 16 lines in memory and writes it to disk only with `--router-log` (the router's log can name peers' addresses) |
| `ssu2.enabled = true`, `ntcp2.enabled = true`, `ntcp2.published = true` | both link layers on the I2P network |
| `notransit = false`, `share = 50` | §7.7 desktop and headless defaults, the values `info.transit` shows (F-6 changes them at run time later) |
| `trust.hidden = true`, `notransit = true` | only with `--router-hidden` (F-14) |
| `httpproxy`, `socksproxy`, `sam`, `bob`, `i2pcontrol`, `http`, `upnp`, `addressbook` `.enabled = false` | F-7: those surfaces are not built; the options stay registered with default false and are written to say so |
| `i2cp.enabled = true`, `i2cp.unixsocket`, `inim.control.unixsocket` | F-8: I2CP and the control channel on Unix sockets in `router/` (0600, same uid only); no TCP listener |
| `reseed.verify = true`, `certsdir` | see §3 |
| `reseed.file` (`.su3`), `reseed.zipfile` (`.zip`) or `reseed.proxy` | §7.8 (b) and (c); without them the router's own list of reseed servers (a) |

Never written: `tunconf`, `tunnelsdir` (refused by the regular image),
`netid` (the I2P network is 2), `nettime` (off by default). `--test-net N`
(1 or 3 … 255, never 2) adds a loopback test network as the stand's routers
use it (`netid`, `host = 127.0.0.1`, `reservedrange = false`, `nat = false`,
`bandwidth = X`, exploratory length 1, `persist.profiles = false`, SSU2 off,
`reseed.urls` empty) and refuses `--reseed-proxy`: it is for WP6's stand runs
and these tests.

There `inimd` also writes the `port` (since 2026-12-30). i2pd alone takes one of
985: `RouterContext::Init` seeds `rand()` with a number below 1000, and the port is
the first number that comes. On a stand several routers run on one machine, so two
of them have the same port once in a thousand pairs, and the second listens
nowhere ([p6-results.md](p6-results.md), "what the red runs led to"). `inimd` makes
it of the profile's directory, the same one at every start, and passes over those
where `/proc/net/tcp` shows a listener; it opens no port itself. On the I2P network
the router chooses as before.

## 3. Finding: reseed is not authenticated by default

i2pd 2.61.0 registers `reseed.verify` with default **false** and downloads
reseed bundles over HTTPS with `verify_none` (`Reseed.cpp`). With the
defaults, anyone on the path to a reseed server can hand a new router a
network of its own choosing (all of its first peers). Packagers set
`verify = true` in their `i2pd.conf`; INIM generates its configuration, so
`inimd` writes `reseed.verify = true` and the certificates directory, and
refuses to start the router on the I2P network with `.su3` reseeding (the
default servers, a `.su3` bundle, the proxy) when no `reseed/*.crt` is found
(`--router-certs DIR`, default `certificates/` next to the router binary).
A `.zip` bundle is never signed: the user vouches for it by naming it.

Reseed through a proxy passes the servers' host names to the proxy (HTTP
`CONNECT`, SOCKS5 by name): no DNS lookup of them on this host. The proxy is
`http://host:port` or `socks://host:port` (the router's own schemes), without
user name or password (they would be shown in `info`).

## 4. A router left over

A router is in its own process group (a terminal's Ctrl-C reaches `inimd`
only; SIGINT would start i2pd's ten-minute graceful shutdown) and is killed
with `kill_on_drop` if its handle is dropped. When `inimd` itself is
SIGKILLed, its router keeps running and holds its pid file (`lockf`), so a
new router of the profile would not start. The next `inimd` — the only owner
of the profile (§9.4) — reads `router/data/i2pd.pid`, and stops that process
only if it belongs to this user and its command line holds
`--conf=<profile>/router/i2pd.conf`: SIGTERM, SIGKILL after 10 s. A reused
pid of another program does not match. Linux's parent-death signal would
need `pre_exec` (unsafe code, forbidden in the workspace).

## 5. Timing

- **Ready limit 30 min.** On a first start i2pd opens I2CP and the control
  channel only after its reseed: `NetDb::Start` retries the servers for 180 s
  (`RESEED_GIVEUP_TIMEOUT`), each attempt with its own TCP timeouts. Killing
  the router earlier would start the reseed over. RD9 measures it: with a
  proxy that refuses, the router is ready about 180 s after its start.
- **Health 3 × 30 s.** A router that stops answering (deadlock, SIGSTOP) is
  killed after about 90–135 s; a busy router has 20 s per check.
- **Stop 10 s.** i2pd stops in about a second on SIGTERM (RD6).

## 6. Not here

Transit changes at run time (`transit.set`, F-6) and storing router choices
in the profile (onboarding, Phase 7): the flags (or `INIM_ROUTER`,
`INIM_ROUTER_CERTS`, `INIM_RESEED_FILE`, `INIM_RESEED_PROXY`) are given at
every start; after the first reseed the router keeps its peers in
`router/data/netDb`. The install layout of the router binary is a packaging
question (`--router` is explicit). The E-9 traffic audit over `inimd` and its
router is WP6 patch 6a ([p4-end-to-end.md](p4-end-to-end.md) §2).

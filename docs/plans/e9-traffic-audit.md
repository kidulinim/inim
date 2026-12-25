# E-9 — traffic audit (design)

Spec v0.12 Appendix C, E-9: "Traffic audit — Only router links, reseed, INIM
data"; §7.8 ("verify by traffic audit (E-9): the only non-router-link traffic
the fork may originate is INIM's"); §15.1 "Traffic audit — No non-I2P traffic
from INIM processes beyond router links and reseed"; §15.3 item 7 ("No
clearnet or public-LeaseSet fallback exists (traffic audit passes)"). Owner,
2026-12-07: E-9 includes interop with stock i2pd routers. Register AC-P1-E09.
No router change is needed: the research found no gap (§2).

- **Criteria:** [`e9-test-matrix.md`](e9-test-matrix.md), fixed before the
  first CI run. **Results:** [`e9-results.md`](e9-results.md).
- **Lane:** L2; no fork patch.
- **CI:** part A is the stand mode `e9`, alone in part 5 of the `e1` job
  ([ci-e1-parts.md](ci-e1-parts.md)), which also builds the two stock
  releases; part B runs in the `build` job on the regular image (V2).

## 1. What is audited, and how

INIM's only process that touches the network in Phase 1 is the router (the
fork). The core reaches it over Unix sockets only (F-8) and opens no network
socket; the same audit is run on `inimd` with the router in front when the
core gets its I2CP binding (Phase 4, AC-T-11 / the product row of §15.1).

The audit records every network system call of the router — `socket`,
`connect`, `bind`, `listen`, `accept`, `accept4`, `sendto`, `sendmsg`,
`sendmmsg` — with strace (`-f`, all threads; `-yy`, every descriptor with its
addresses; `-s 0`, no payload). A call that fails counts too: the audit is
about what the router tries to reach. `e9-audit.py` puts each call in one
class; anything not allowed is a violation.

Two parts, because one environment cannot show both:

| Part | Where | What it shows |
|---|---|---|
| **A** | stand mode `e9`, four routers on loopback, **the two floodfills stock i2pd** (ff1 2.61.0, until 2026-12-24 the pinned base without a patch; ff2 3.0.0.1, the latest upstream release), srv and cli the fork | In operation, with INIM's traffic flowing, the fork routers' calls go only to other routers' published addresses (NTCP2), their own listener, their own I2CP and control sockets, or the kernel (netlink). The fork interoperates with stock routers: its LeaseSets are stored on and looked up from stock floodfills, its tunnels run through stock routers, its RouterInfo is accepted. The floodfills receive no LeaseSet but INIM's Encrypted LS2 (type 5): no public LeaseSet. |
| **B** | `build` job, the regular image, **default configuration**, an empty data dir, in a network namespace of its own (loopback only) | Before it knows any router, the router tries to reach only its reseed servers: every name it resolves is a reseed host, every TCP connect goes to such a host's address on its URL's port, nothing else (no NTP, no UPnP/SSDP, no IPv6, no other name). A resolver inside the namespace answers every A query with an address of its own (198.18.0.0/15, never routed) and records the name, so the connects can be attributed. |

Part A cannot show reseed (the stand reseeds from a local zip, by design);
part B cannot show router links (it has no peers). Together: router links,
reseed, INIM data — and nothing else.

## 2. What the router does — read from the code (fork `0001–0021`)

| Source of traffic | In the fork | Code |
|---|---|---|
| Proxies, SAM, BOB, web console, I2PControl, UPnP, address book subscriptions | not built, or refused at start (F-7, patch 0014) | `InimSurfaces.cpp`, f7-surface-check |
| I2CP and the control channel | Unix sockets only; TCP only with `i2cp.tcp` (F-8) | `InimLocalSocket.cpp` |
| NTP time sync | `nettime.enabled` default false (stock default) | `Config.cpp`, `NTPTimeSync` |
| Reseed | only when the netDb is below `reseed.threshold` (25) or has fewer than 5 floodfills, at start: `reseed.file`, else `reseed.zipfile`, else up to 10 of `reseed.urls` (15 HTTPS hosts by default) per round, a round every 30 s, for 180 s; `reseed.floodfill` is ignored; Yggdrasil URLs only with `meshnets.yggdrasil` | `NetDb::Start`, `Reseeder::Bootstrap`, `ReseedFromServers` |
| Router links | NTCP2 (TCP) and SSU2 (UDP) to the addresses in other routers' RouterInfos | `Transports` |
| A local destination other than INIM's | none: no shared local destination (F-7), tunnels.conf only in test images and not configured | `ClientContext` |
| A public LeaseSet | an I2CP session that can publish must require DH client auth (patch 0020, B-01/B-03); every INIM LeaseSet is an Encrypted LS2 (type 5) | `I2CPSessionOptionsError` |

## 3. Part A, stand mode `e9`

As every owner mode: I2CP and the control channel over Unix sockets, no test
hooks; S (`srv.keys`) on srv, C on cli, each an owner with its own Encrypted
LS2 listing the other, allowlist on with the other's static key, key rings
both ways. New for E-9:

- `e1-stand.sh` starts each router under strace when `E1_STRACE_DIR` is set
  (the trace of every start appended to `<router>.strace`; the pid file still
  holds the router's pid) and takes a binary per router from `I2PD_<router>`.
  `e1-run.sh` sets `I2PD_ff1` / `I2PD_ff2` from `E1_STOCK_FF1` /
  `E1_STOCK_FF2` and refuses to start if they are not stock i2pd 2.61.0 and
  3.0.x (`--version`, and no "INIM fork" string in the binary).
- S's and C's sessions set `explicitPeers` to the two stock routers, so every
  tunnel of theirs, and so every INIM message, goes through both.
- The probe: both owners published and stored on both stock floodfills, S's
  publication verified; key rings; each resolves the other; 20 datagrams each
  way.
- After the stand stops, `e9-audit.py stand` classifies each router's trace;
  the traces stay outside the evidence (only classes and up to 10 sample
  lines per router go to `e9.txt`).

## 4. Part B, `e9-coldstart.py`

`sudo unshare --net --mount -- python3 -I e9-coldstart.py --i2pd ./i2pd
--build regular` in the build job. In the new namespaces: loopback up, the
namespace's `/etc/resolv.conf` (nameserver 127.0.0.1) and `nsswitch.conf`
(`hosts: files dns`) bind-mounted, the resolver started, then the router with
an empty data dir and a config that sets only `loglevel = info`,
`i2cp.enabled`, `i2cp.unixsocket` and `inim.control.unixsocket` (I2CP needs a
socket path, F-8). It runs under strace until its reseed gave up and I2CP
answers (about 3.5 minutes), then 20 s more, then SIGTERM.

## 5. Not covered

- `inimd` (Phase 4 WP6 patch 6a: the same audit over `inimd` and its router,
  [p4-end-to-end.md](p4-end-to-end.md) §2) and the frontends (their only way
  out is `inimd`'s socket).
- SSU2 in operation: the stand runs NTCP2 only (as every mode); part B shows
  SSU2 binds its port and sends nothing without peers. SSU2 traffic is to
  router addresses by construction (Phase 4, real network).
- A successful reseed over HTTPS and the real network (Phase 4): part B
  shows where the router goes, not what the servers answer.
- Java I2P routers (no Java router on the stand; the real network mixes
  them, Phase 4).

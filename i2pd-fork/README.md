# INIM i2pd fork

Patch series on the pinned base
[i2pd-hardened](https://github.com/kidulinim/i2pd-hardened) 3.0.0.1-hardened2, which is
`PurpleI2P/i2pd` 3.0.0.1 with later corrections (see [UPSTREAM.md](UPSTREAM.md)
and [DEPENDENCIES.md](../DEPENDENCIES.md)), implementing the fork requirements of
the specification (Appendix A). A patch keeps its number for good; the missing numbers
`0013`, `0017`, `0018`, `0023` and `0025` are in the base since 2026-12-24.

## Why a fork

Stock i2pd has `i2cp.leaseSetPrivKey`: one client-auth key per session. INIM needs
one credential per contact, revocable at runtime, and I2CP must be able to resolve
Secret (b33) destinations. The fork adds that and hardens I2CP access.

## Patch series

| Patch | Requirement | Content | Tests |
|---|---|---|---|
| `0001` | F-1 | Key ring per remote Destination, keyed by the blinded identity `SHA256(sigtype ‖ signing pubkey)` (what a b33 carries), never by the rotating store hash. Copies under a mutex, zeroized on removal. No legacy shared-key mode; a missing entry means decrypt without a key (fail closed, ADR-019); a remote LS2 without per-client auth is rejected. `RemoveKeyRingKey` evicts the cached LeaseSet (ident and store hash) and revokes the peer's ECIES-X25519 sessions and tag sets (`RevokeECIESx25519Session`). Revoke-path operations run in the destination thread (ADR-008). | `tests/test-keyring-revocation`; E-1 cases 2–5, 7 |
| `0002` | F-11 | I2CP `HostLookup` of a blinded (b33) name via `RequestDestinationWithEncryptedLeaseSet` on the session's own destination and key ring; resolved identity returned in `HostReply`; decryption failure → immediate null reply. `CreateSession` with `i2cp.leaseSetPrivKey` is refused. | E-1 cases 1–6 |
| `0003` | — (test only) | E-1 hooks compiled only with `-DINIM_TEST_HOOKS`: key-ring preload (`inim.test.keyring`) and live key removal (`inim.test.keyremove`), see [design note](../docs/plans/e1-test-hook-design.md). Absent from regular builds (CI checks with `nm`). | `tests/test-keyring-preload`; all E-1 cases |
| `0004` | F-4 | Inbound allowlist by the sender's ECIES-X25519 static key, gated in `HandleNewIncomingSession` after the static key is decrypted and before the payload: anonymous (zero-key) and unknown senders dropped; an allowlisted key is accepted only after the payload AEAD succeeds; ElGamal/AES new sessions dropped when enabled. No reply on drop; counters per reason, at most one log line per 60 s. `RemoveAllowedStaticKeys` revokes the sessions and tag sets keyed by the removed keys. Options `inim.allowlist`, `inim.allowlist.key.nnn`. [Design](../docs/plans/f4-interception-point.md). | `tests/test-allowlist`; stand modes `f4allow`, `f4deny`, `f4revoke` |
| `0005` | — (test only) | F-4 hook compiled only with `-DINIM_TEST_HOOKS`: live allowlist add/remove through the trigger file `inim.test.allowlistctl`, one log line with allowed keys and ECIES sessions before/after. | `f4revoke` |
| `0006` | F-4 | The allowlist options are read by `LeaseSetDestination`, so I2CP sessions (`I2CPDestination`, the INIM path) get them; before, only `ClientDestination` read them ([ADR-018](../docs/adr/ADR-018-encrypted-leaseset-construction.md), fact 5). | `tests/test-allowlist` check 5; `elsdeny` |
| `0009` | F-5 | Events on the INIM control channel after `subscribe {dest, events?}`: `ready` (IsReady changes), `leaseset_published` (DeliveryStatus, not a proof), `leaseset_verified` / `leaseset_verify_failed` (the floodfill's copy byte-equal or not), `session_up` / `session_down` (ECIES session map), `drops` (F-4 totals at the log cadence). Fixes upstream's type-5 publish verification, which compared the router's own buffer (ADR-018 fact 6). `DestinationEventListener` runs in the destination's thread; a control connection with 4 096 queued frames is closed. [Design](../docs/plans/f5-events.md). | `tests/test-events` (E1–E6); stand modes `ev1`, `ev2` |
| `0010` | — (test only) | Compiled only with `-DINIM_TEST_HOOKS`: the floodfill's debug line `NetDb: DatabaseLookup for <key> received flags=F` gains ` reply tunnel <id> via <gateway>`, and a destination logs `Destination: DatabaseLookup for <key> sent to <floodfill> reply tunnel <id> via <gateway>` before it sends a LeaseSet lookup. A reply tunnel belongs to one router, so the stand can tell whose lookup a floodfill saw. E-1 cases 5 and 6 need this: srv's own publish verification looks up the same store hash ([matrix note](../docs/plans/e1-test-matrix.md#case-5--key-removed-while-a-leaseset-is-cached)). Regular builds: upstream line unchanged, nothing new. | `e1-selftest.sh` T140–T153; `case5` and `case6` positive controls |
| `0012` | F-9 | Datagram2/3 over I2CP ([design](../docs/plans/f9-datagrams.md)). I2CP passes datagrams through, so protocols 19/20 work without a router change; what I2CP loses is the ratchet session a message came through. Session option `inim.requireDatagramSender`: before a Datagram2/3 reaches the client, the router binds the claimed sender to the delivering session's static key through the sender's cached LeaseSet (`bound`), or verifies a Datagram2 signature over this Destination's hash (`signed`); `key_mismatch`, `no_leaseset`, `no_session`, `bad_signature`, `malformed` are dropped and counted (one summary line per 60 s at most). One gzip member with FLG = 0 only. `FindCachedLeaseSet`: no lookup on inbound traffic. | `tests/test-datagram-sender` (P1–S3, mutations M1–M11); stand mode `dg1` |
| `0014` | F-7 | Nothing but INIM's Destination ([design](../docs/plans/f7-surfaces.md)). Not built: HTTP/SOCKS proxies, SAM, BOB, the torrents client of i2pd 3.0, web console, I2PControl, UPnP (`make USE_UPNP=yes`, `make TORRENTS=yes` and CMake `WITH_UPNP`, `WITH_TORRENTS` stop with an error). No shared local destination (an I2CP lookup before `CreateSession` gets a null reply). Address book off: b32/b33 parsing only, no storage, download or lookup. `tunnels.conf` server tunnels only in `-DINIM_TEST_HOOKS` images (the e1 stand's srv); the regular image has no tunnels code. An option that asks for a stripped surface (`httpproxy`, `socksproxy`, `sam`, `bob`, `http`, `i2pcontrol`, `upnp`, `addressbook` `.enabled`; regular image: `tunconf`, `tunnelsdir`) stops the router before NetDB with exit 1 and one line naming them. Also: `i2pd` links the client library first; `test-control` C7 race fixed. | `tests/test-stripped-surfaces` (both images), `scripts/f7-build-check.sh` and `scripts/f7-surface-check.py` in CI ([criteria](../docs/plans/f7-test-matrix.md), [results](../docs/plans/f7-results.md)) |
| `0020` | Appendix B (B-01, B-03) | An I2CP session that can publish its LeaseSet must set `inim.requireClientAuthLeaseSet=true` and may not ask for `i2cp.leaseSetType` other than 5 or `i2cp.leaseSetAuthType` other than 1; otherwise `CreateSession` is refused (`SessionStatus` 4, `I2CP: B-01/B-03: session refused: <reason>`). A reconfigure that would make such a session public is refused (`SessionStatus` 3). F-12 with the require option refuses a PSK-authorized LeaseSet (`per-client auth is PSK, not DH`): before, one whose key was the session's own decrypted and was accepted ([design](../docs/plans/appendix-b.md)) | `test-i2cp-session-options` P1–P4, `test-i2cp-els` L11; stand mode `apb` |
| `0021` | F-4 (both ways), E-5 | With the allowlist on, a destination neither opens nor uses a session with a static key that is not on it (`GetRoutingSession` gives none; ElGamal destinations none; routers unchanged), and a New Session Reply from such a key is dropped and counted as `not_allowlisted`. Refusals counted and logged `Garlic: F-4 outbound session to a non-allowlisted key refused` (first at once, then at most once a minute); over I2CP the send gets `MessageStatus` 5. Before, one send by the owner re-opened a revoked contact's session past the allowlist ([design](../docs/plans/e5-revoke.md)). Not for i2pd-hardened. | `test-allowlist-outbound` (O1–O7); stand mode `e5` |
| `0022` | F-4, F-5 (ADR-025 amendment item 2) | With the session option `inim.pinRemoteKeys=true`, `GetRoutingSession` gives no session, new or existing, to a remote Destination whose ECIES-X25519 static key is not among the static keys the key ring holds for it (`keyring.set` field `static`, keyed by the remote's key-ring id, so it does not matter how its LeaseSet reached the cache); no entry or no key list is a refusal (fail closed); routers unchanged. Checked after F-4's outbound check; counted and logged `Garlic: outbound session to a key not pinned for its destination refused` (first at once, then at most once a minute). New F-5 event `outbound_refused` {`remote`, `static`, `reason` `allowlist` \| `pinned`}, also for 0021's refusals, so the core learns which key of which remote was refused (a `MessageStatus` 5 does not say). Over I2CP the send gets `MessageStatus` 5. Not for i2pd-hardened. | `test-outbound-pinned` (Q1–Q9, both images) |
| `0024` | F-1, F-4 | (1) A revocation ends every session of the peer, also one opened at the same time as ours and so not in the session table (100 of 100 messages of a revoked peer were taken over it), and one not answered yet. (2) With the allowlist on every message of an established session is checked against it, and a session out of the table is put back into use only for a key on it. (3) `keyring.remove` of a key that stays on the allowlist (INIM's reset on a contact's `HELLO`) does not cut the session the contact has just opened: nothing more is sent over it, but it is received over for 180 s. The rest of the former `0024` and `0025` (a New Session Reply answered; an unanswered session sent over for 15 s and received over for 180 s) is in the base. | `test-ratchet-sync` (SY1–SY13, both images); stand rows TS15, TS23 |
| `0026` | F-1, F-12 | No lookup by the identity hash of a destination that publishes an Encrypted LeaseSet2 ([design](../docs/plans/f13-netdb.md#4-a-leaseset-that-ends-0026)): in the last five seconds of its LeaseSet, and after that end, the router asks by the blinded key it was found by; an INIM session (`inim.requireClientAuthLeaseSet`) asks by no identity hash at all (refused, counted, one log line a minute). Before, the lookup found nothing and told the floodfills the constant hash the daily one hides. | `tests/test-open-hash` OH1–OH6; `nh1` |
| `0027` | — (ADR-023, ADR-025) | A pool that has no tunnel of its own yet builds its first ones through exploratory tunnels, not through a random one of all: another lane's inbound tunnel stands in that lane's LeaseSet. | `tests/test-tunnel-build-path` TP1–TP3 |
| `0028` | — | A message does not lie in the router until the next one comes: the threads of the tunnels, transit tunnels and network database look into their queue before they wait; a transit tunnel's gathered messages are sent on also when a message that is no tunnel's follows. | `tests/test-queue-wait` QW1–QW4 |
| `0029` | F-13 | `netdb.put`, `netdb.get` on the control channel ([design](../docs/plans/f13-netdb.md)): a type-5 LeaseSet the core built, to the 1–8 nearest floodfills of a kind (i2pd or Java I2P, told by the costs of a RouterInfo's addresses) for its day; every different copy the nearest ones hold for up to 8 keys. The nearest are looked for by asking those we know, with a hash that lies near the slot and is not the slot's; a pair of tunnels of its own for each operation; an answer within 60 s, zeros if it cannot be done; nothing in the router's cache, no hash in the log. | `tests/test-netdb` ND1–ND19, `test-tunnel-build-path` TP4; `nd1` |
| `0030` | — | A LeaseSet request with no floodfill left to try fails instead of crashing the router (a destination without tunnels on a router that knows one usable floodfill; [found](../docs/plans/f13-netdb.md#7-a-crash-0030) on the stand). | `tests/test-netdb` LR1; `nd1` S11 |
| `0031` | F-14 | A hidden router ([design](../docs/plans/f14-hidden-router.md)), `trust.hidden`: its RouterInfo goes to no floodfill and has no address; it searches the network database through tunnels only and connects only to routers that publish an address and are no floodfills; new identity and transport keys at every start, in memory; the last router of an inbound tunnel is one it is connected to, and that session is opened anew as long as the tunnel lives; no lane's tunnel through a tunnel of a single hop or none; no transit; no profiles of neighbours on the disk. `transit.get` also says how many routers it knows, may connect to and is connected to. | `tests/test-hidden-router` HR1–HR9, HR11; `test-transit` T2; `hr1` |
| `0032` | — | A RouterInfo given to a peer is refreshed first when it is older than 30 minutes: timers stand still while a device sleeps, and others refuse an old one. | `tests/test-hidden-router` HR10 |
| `0033` | — | A destination's next LeaseSet is stored before floodfills drop the one before ([found](../docs/plans/leaseset-renewal.md) in a red run): one inbound tunnel gets its successor 450 s after the newest was created, tried again every 15 s. Before, no floodfill had the LeaseSet for 20 to 50 s of every ten minutes. | `tests/test-tunnel-build-path` TP5–TP7; `hr1` row 7 |
| `0034` | — | A LeaseSet is published as soon as it can be ([design](../docs/plans/leaseset-renewal.md#6-a-leaseset-as-soon-as-it-can-be-fork-patch-0034)): while a tunnel is missing the next attempt after 0.7 s, then twice as long, not after 11.2 s; not confirmed: the next floodfill at once, three times, not after 20 s; within the 20 s between two publications what is left of them is waited for. | `tests/test-leaseset-publish` LP1–LP3; `hr1` row 8 |
| `0035` | F-14 | A hidden router in another network ([design](../docs/plans/network-changed.md)). It connects to six routers only, the same six in the network of the same name (`trust.network`) and in all without a name, and all its tunnels begin or end there. `network.changed` {`network`} on the control channel (router-level; answer `new_identity`): sessions and tunnels end silently, a new identity, keys, port and first routers, tunnels at once; Destinations and their sessions stay, contacts of the last ten minutes get the new LeaseSet. Destinations nobody talks with come back at random times within a minute, one with `inim.quietMove` when its next LeaseSet was due, so that nobody sees that they belong together. When its own address is another one (IPv6: the first 64 bits) it ends everything by itself before it connects to anybody, and gives the name of the network ten seconds to come; SSU2 is bound to the address it started with. Not hidden: `network.changed` ends sessions and tunnels and keeps the identity. | `tests/test-first-routers` FR1–FR8, `tests/test-network-changed` NC1–NC9, `tests/test-leaseset-publish` LP4, LP5, `tests/test-ratchet-sync` SY14, `tests/test-transit` T10; `hr1` rows 8, 9 |
| `0036` | — | Every I2CP session has an id of its own. i2pd took two random bytes; when another session had them, the new one was refused, and when it ended the entry of the other one was removed: its Destination was not found any more (`keyring.*`, `allowlist.*`). Found in run [51803495770](https://github.com/kidulinim/inim/actions/runs/51803495770) (row SD8). A session that is refused has no id now, and only its own entry is removed. | `tests/test-i2cp-session-id` SI1–SI6 |
| `0037` | — | A message nobody answers ([design](../docs/plans/silent-path.md)). The next one goes through another tunnel of theirs and another one of ours when nothing has come for 0.95 s or an acknowledgement is overdue (all attempts went the same way for up to two minutes); after two ways and three seconds the present LeaseSet is asked for. A hidden router asks through the inbound tunnels of a neighbour as soon as there is a new session with it: i2pd up to 3.0.1 may go on sending to the one that has ended. The same for all inbound tunnels of a destination that nobody answers. A tunnel silent for four seconds is replaced and out of the LeaseSet. After `network.changed` contacts whose own LeaseSet has ended here get the new one too; found in run [52160710655](https://github.com/kidulinim/inim/actions/runs/52160710655) (row HD4). | `tests/test-silent-path` SP1–SP12 |
| `0038` | F-15 | Every New Session Reply has an ephemeral key of its own ([design](../docs/plans/ratchet-replies.md)). i2pd made the later ones with the first one's: one keystream for all replies of a session, so whoever saw two of them had the XOR of their contents (headers and frames; texts are inside MLS). Upstream too; Java I2P is right. | `tests/test-ratchet-reply-keys` K1–K6 |
| `0039` | F-15 | The key of a tagset's first message is kept when a later one comes first; before, that message could not be read. | `tests/test-ratchet-order` O1, O2 |
| `0040` | F-15 | A session is received over for as long as the peer uses it, also when we send over another one (before: 180 s from our reply on, then what came was lost), and one the peer has replaced for 180 s more. | `tests/test-ratchet-talk` P1, P2, T1, T2; `test-ratchet-sync` SY10 |
| `0041` | F-10 | The I2CP server's thread stops before its sessions are closed. It ends a session itself when its client leaves; one that left at the moment of `I2CPServer::Stop` was ended by two threads, its socket closed twice: a router of its own crashed, and in an embedded one `inim_router_stop` ended there and left tunnels, transports and the NetDb running. Found in run [52305321973](https://github.com/kidulinim/inim/actions/runs/52305321973). Upstream too. | `tests/test-i2cp-stop` E1, E2; `test-embed` E7 |
| `0042` | — (test only) | What tunnels of a real network do to a message, for a stand on one machine (experiment E-13): `inim.test.path=<file>` gives each tunnel a delay, a speed, a queue and losses of its own, or the rule by which a Java router drops; `line` is the speed of the way out of the router, so that an NTCP2 queue can grow there at all. In `TunnelGateway::SendBuffer` and in the sending of NTCP2; the words of the file are at the top of `libi2pd/TestPath.h`, ready files in [`scripts/paths`](scripts/paths). Compiled only with `-DINIM_TEST_HOOKS` (CI checks with `nm`). | `tests/test-path` TP1 … TP7 in both images, TP8 … TP10 in the test-hook image ([criteria](../docs/plans/e13-test-matrix.md)) |
| `0043` | — | NTCP2: a handshake that is over (the peer gone, or silent for 10 s) no longer keeps others from its address out until the next cleanup, up to 33 s. Whoever was refused and had no other way to the router (SSU2; a stand has none) took it for unreachable for up to 8 minutes: the same router started again, or another one behind the same NAT. Found by run [52527936931](https://github.com/kidulinim/inim/actions/runs/52527936931), row GF2. Upstream too. | `tests/test-ntcp2-pending` PS1 … PS3 (both images) |
| `0019` | F-10 | Embedded router ([design](../docs/plans/f10-embedded-android.md)): C API `daemon/InimEmbed.h` (`inim_router_start`, `inim_router_i2cp_connect`, `inim_router_control_connect`, `inim_router_set_online`, `inim_router_stop`, …) in `libi2pdembed.a`; `i2cp.embedded` and `inim.control.embedded` (no listener, socketpair ends only); `I2CPServer` keeps a work guard (an adopt-only server never served); option and config errors throw instead of `exit ()` in embedded mode; every object compiled with `-ffile-prefix-map` (reproducible builds). Android library and reproducibility: `scripts/build-android.sh`, `scripts/f10-repro-check.sh`. | `tests/test-embed` (both images); CI job `f10` (V9, V10) |
| `0016` | F-6 | Runtime transit policy over the control channel ([design](../docs/plans/f6-transit-policy.md)). Router-level operations (no `dest`): `transit.get`; `transit.set` {`enabled`, `share` 0–100, `max_tunnels` 1–100 000} applied in the router thread, the answer is the state read back there (router-confirmed); `router.subscribe` / `router.unsubscribe`; event `transit` (`reason` `control` or `router`, e.g. the graceful shutdown on SIGINT). The congestion cap (`G` while transit is off) is recomputed at once; running transit tunnels are not cut. `m_AcceptsTunnels`, the share and the transit limit are atomics; the transit thread counts accepted and declined build request records. | `tests/test-transit` T1–T9 (both images); stand mode `tr1` ([criteria](../docs/plans/f6-test-matrix.md), [results](../docs/plans/f6-results.md)) |
| `0015` | F-8 amendment | Owner decision 2026-12-11 (ADR-008): a start error of I2CP or the control channel stops the router, exit 1, one line (`INIM fork F-8: …`). Before NetDB: the listen policy and both socket paths (`LocalServersStartError`, same `UnixSocketPathError` as `ListenUnixSocket`; nothing at the path is touched, a stale socket is still replaced). After the client context: an error found only then (missing directory, I2CP TCP port in use) stops the router with a clean shutdown. `0008` reported these errors only with `ThrowFatal`, a no-op on Linux. | `tests/test-i2cp-unix` U7, U8; `scripts/f7-surface-check.py` rows D1–D8 ([criteria](../docs/plans/f8-test-matrix.md), [results](../docs/plans/f8-results.md)) |
| `0011` | E-6 | F-12 refuses an Encrypted LeaseSet2 over 4040 bytes, the largest i2pd floodfills flood (INIM format: T ≤ 83 client entries + leases), found by E-6 ([results](../docs/plans/e6-results.md)). | `test-leaseset-limits` (size formula; F-12 cap at T = 83/84; and what the base has: guard-page ingestion and read, DatabaseStore of a 4071-byte LeaseSet within its buffer) |
| `0008` | F-8 | I2CP and the INIM control channel over local sockets. `i2cp.unixsocket` puts I2CP on a Unix socket (mode `0600`, peer uid must equal the router's); the TCP listener exists only with `i2cp.tcp = true` (default false), and `i2cp.enabled` without either stops the router (since `0015`; before it, I2CP was only not started). `AdoptSocket (fd)` takes a `socketpair` end from an embedding app. The control channel (`inim.control.unixsocket` or `AdoptSocket`) carries length-prefixed strict deterministic CBOR (ADR-003 profile): `hello`, then `keyring.set` / `keyring.remove` (F-1), `allowlist.set` / `allowlist.add` / `allowlist.remove` (F-4) and `status` on a local destination, each run in the destination's thread (ADR-008). [Design](../docs/plans/f8-control-channel.md). | `tests/test-cbor` (K1–K9), `tests/test-control` (C1–C9), `tests/test-i2cp-unix` (U1–U6); stand modes `ctl1`, `ctl2` |
| `0007` | F-12 | I2CP ingestion of an Encrypted LeaseSet2 built and signed by the client with per-client DH auth (ADR-018). The router reads the inner layer with the session's ECIES-X25519 LeaseSet key, which the client lists as one client-auth entry (self entry). It accepts only if: the outer signature and this identity's blinded key for the published UTC day verify, the expiry stays within that day, the inner layer is a standard LS2 of this identity listing the session key, and per-client auth is present when required. The store hash is that day's; otherwise nothing is published. A not-newer `published` is refused. Option `inim.requireClientAuthLeaseSet` refuses every other LeaseSet type. | `tests/test-i2cp-els` (L1–L10, I1–I5); `els1`, `els2`, `elsdeny`, `elsrevoke` |

Corrections the fork carried before and the base has now, with where each comes from:
[UPSTREAM.md](UPSTREAM.md#in-the-base). Their tests still run in CI in both images:
`test-ratchet-static-key` (`0013`), `test-log-stop` (`0018`), `test-new-session-replay`
(`0023`), stand mode `lsq1` (`0017`), and the base's own `test-leaseset-verify`.

## Requirements status (Appendix A)

| ID | Status |
|---|---|
| F-1 | done — patch 0001, verified by E-1 |
| F-11 | done — patch 0002, verified by E-1 |
| F-2 | ADR-018: fork part = republish acceptance (F-12, `elsrevoke`) and the confirmation event (with F-5); the client list is built by the core |
| F-3 | ADR-018: done by the core (padding buckets from E-6); nothing in the fork |
| F-4 | done — patch 0004, verified by CI run [47668564077](https://github.com/kidulinim/inim/actions/runs/47668564077): 13/13 modes PASS ([criteria](../docs/plans/f4-test-matrix.md), [results](../docs/plans/f4-results.md)); options for I2CP sessions: patch 0006, verified by CI run [47778299808](https://github.com/kidulinim/inim/actions/runs/47778299808) (17/17 modes) |; amended by patch 0021 (both directions, E-5) — verified by CI run [49534927143](https://github.com/kidulinim/inim/actions/runs/49534927143)
| F-5 | done — patch 0009, verified by CI run [48239812765](https://github.com/kidulinim/inim/actions/runs/48239812765): 23/23 modes PASS ([criteria](../docs/plans/f5-test-matrix.md), [results](../docs/plans/f5-results.md)); the `case5` measurement fault of run 48097667452 was fixed by `0010` |
| F-6 | PASSED — patches 0016 (`transit.get`, `transit.set`, `router.subscribe`, `transit` event), 0017 (I2CP LeaseSet queue, mode `lsq1`), 0018 (logger stop, `test-log-stop`); unit test `test-transit`, stand mode `tr1`; 27/27 modes in CI run [48985755875](https://github.com/kidulinim/inim/actions/runs/48985755875) ([results](../docs/plans/f6-results.md)) |
| F-7 | PASSED — patch 0014 (proxies/SAM/BOB/web console/I2PControl/UPnP/shared destination/address book removed; tunnels.conf only in test images) + patch `0015` (F-8 amendment: an I2CP or control-channel start error stops the router); 12 unit tests both images, `f7-surface-check` 99/96; CI run of record https://github.com/kidulinim/inim/actions/runs/48783172815, 25/25 modes, V1–V8 ok ([criteria](../docs/plans/f7-test-matrix.md), [results](../docs/plans/f7-results.md)) |
| F-8 | done — patch 0008, verified by CI run [47875968196](https://github.com/kidulinim/inim/actions/runs/47875968196): 19/19 modes PASS ([criteria](../docs/plans/f8-test-matrix.md), [results](../docs/plans/f8-results.md)) Amended by `0015` (start errors stop the router, owner decision 2026-12-11), re-verified in the F-7 run of record. |
| F-9 | PASSED — patch 0012 (sender check `inim.requireDatagramSender`, I2CP payload limit) + patch 0013 hardening (static key read only for X25519-based key types); unit tests `test-datagram-sender` (ASan clean, M1–M11 killed) and `test-ratchet-static-key`, stand mode `dg1`; CI run of record 48592462372, 25/25 modes, V1–V8 ok ([criteria](../docs/plans/f9-test-matrix.md), [results](../docs/plans/f9-results.md)) |
| F-10 | PASSED — patch 0019 (embedded router, C API, no listener) + `build-android.sh` (`libinim_i2pd.so`, arm64-v8a, API 26) + `f10-repro-check.sh` (reproducible); unit test `test-embed`; 27/27 modes in CI run [49121345409](https://github.com/kidulinim/inim/actions/runs/49121345409) ([criteria](../docs/plans/f10-test-matrix.md), [results](../docs/plans/f10-results.md)) |
| F-13 | implemented — patch `0029` (2026-12-24; CI runs 51544051631, 51544035948) ([design, criteria](../docs/plans/f13-netdb.md)) |
| F-14 | PASSED — patch `0031`, unit test `test-hidden-router`, stand mode `hr1`, 36/36 modes in CI run [51812707375](https://github.com/kidulinim/inim/actions/runs/51812707375) ([design, criteria, results](../docs/plans/f14-hidden-router.md)); few neighbours and a new identity when the network changes: patch `0035` ([design, criteria](../docs/plans/network-changed.md)) |
| Appendix B | B-01 … B-07 verified in stand mode `apb`; B-01/B-03 enforced by patch 0020 — done — CI run 49414963486 ([criteria](../docs/plans/appendix-b-test-matrix.md), [results](../docs/plans/appendix-b-results.md)) |
| F-12 | done — patch 0007 (ADR-018, accepted 2026-12-07 by the owner), verified by CI run [47778299808](https://github.com/kidulinim/inim/actions/runs/47778299808): 17/17 modes PASS ([criteria](../docs/plans/adr018-test-matrix.md), [results](../docs/plans/adr018-results.md)) |

## Layout

- `patches/` — the series, applied in order with `git am` on the pinned base.
- `scripts/apply-patches.sh` — sequential `git am`; prints `OK: N patch(es) applied` and the applied ids.
- `scripts/ci-evidence.sh` — validates a run and records it in the `ci-evidence` branch.
- `scripts/e1-*.sh`, `e1-probe.py`, `e1-keyhelper.cpp`, `ci-e1-cases.sh` — the stand and runner: E-1 modes, the F-4 modes `f4allow`, `f4deny`, `f4revoke`, the ADR-018 modes `els1`, `els2`, `elsdeny`, `elsrevoke` (srv's Destination as an I2CP session that builds its Encrypted LeaseSet2; `e1-keyhelper build-els` stands in for the core), the F-8 modes `ctl1`, `ctl2` (I2CP and the control channel on Unix sockets only), the E-2 mode `e2` (one client session whose key ring holds 24 peers, set over the control channel; 25 owner sessions on srv), the E-4 mode `e4` (owner sessions on srv and cli; the server replies to a client whose Encrypted LeaseSet it cannot decrypt, until the client's bundled LeaseSet expires), the E-6 mode `e6` (srv's owner session republishes with T = 4, 16, 32, 64, 82 client entries + leases; each version resolved on cli with a credential only that version lists; `E6_POINTS` for local over-limit research runs), and the F-9 mode `dg1` (owner sessions S with `inim.requireDatagramSender` and S2 without on srv, C and T on cli; Datagram2/3 built by the probe; C's claim of T's identity dropped by S, delivered by S2), and the Appendix B mode `apb` (13 Destinations on srv: sessions refused at creation or on reconfigure, LeaseSets refused one at a time, the `dh`/`psk`/`leaseSetSecret` options without effect; rows decided by `apb-verdict.py`). `e1-parts.txt` lists the modes of each CI part (`e1-parts.sh` reads it).
- `scripts/f7-build-check.sh`, `f7-surface-check.py` — F-7: sources not built (archive members, objects, symbols, UPnP and torrents refused) and the offline router's surfaces (listening sockets from `/proc`, log, data dir, shutdown, every refusal).
- `scripts/inimctl.py` — control-channel client (CBOR profile, framing, `hello` / `req`); `--selftest` checks it against RFC 8949 vectors.
- `UPSTREAM.md` — pinned base and rebase rules.

## Building

```bash
git clone https://github.com/kidulinim/i2pd-hardened.git i2pd-src
cd i2pd-src
git checkout a9e389b932193a6b1a562110e3a554b29f0c2719   # pinned commit, tag 3.0.0.1-hardened2
bash ../i2pd-fork/scripts/apply-patches.sh
make -j"$(nproc)"                                        # regular build
# test-hook build for E-1:
#   make clean && make -j"$(nproc)" NEEDED_CXXFLAGS="-DINIM_TEST_HOOKS"
cd tests && make test-keyring-revocation test-keyring-preload test-allowlist \
     test-i2cp-els test-cbor test-control test-i2cp-unix test-events \
     test-leaseset-limits test-datagram-sender test-ratchet-static-key \
     test-stripped-surfaces \
  && for t in test-keyring-revocation test-keyring-preload test-allowlist \
       test-i2cp-els test-cbor test-control test-i2cp-unix test-events \
       test-leaseset-limits test-datagram-sender test-ratchet-static-key \
       test-stripped-surfaces; do ./$t || break; done     # all of them: the workflow
# F-7 checks (inside i2pd-src, after each build; "hooks" after the test-hook build):
#   bash ../i2pd-fork/scripts/f7-build-check.sh regular
#   python3 -I ../i2pd-fork/scripts/f7-surface-check.py --i2pd ./i2pd --build regular
```

Requires a C++20 compiler, Boost (program_options), OpenSSL, zlib. After a
change to a header, run `make clean` first: objects of other directories that
include it are not always rebuilt, and a mixed build can crash at shutdown. After a change to the file lists (`filelist.mk`) delete `libi2pdclient.a`
(or `make clean`): `ar -r` adds members but never removes one, so a source taken out of
the build stays in the archive (`f7-build-check.sh` N1 would show it).

## CI and evidence

Workflow `build-i2pd-fork` (starts by itself on a branch `l3/…` that changes `i2pd-fork/`): job `build` applies the
series, builds regular and test-hook images and runs the unit tests; job `e1`
runs in five parallel parts ([`ci-e1-parts.md`](../docs/plans/ci-e1-parts.md)); each part
builds the test-hook image and runs its stand modes from `scripts/e1-parts.txt` (36 modes
in all: 10 E-1, 3 F-4, 4 ADR-018, 2 F-8, 2 F-5, 1 E-2, 1 E-4, 1 E-6, 1 F-9, 1 E-3, 1 E-10,
1 F-6, 1 `lsq1`, 1 Appendix B `apb`, 1 E-5, 1 E-7, 1 E-9, 1 F-13 `nd1`, 1 `nh1`, 1 F-14 `hr1`); job `f10`
builds the Android library and checks reproducible builds. Each run is
recorded in the `ci-evidence` branch under `runs/<commit>/` with a `STATUS.md`
index. A run counts only if the validators pass:

- V1 — `OK: N patch(es) applied` with N = number of files in `patches/`
- V2 — every unit-test marker present (key-ring revocation, preload, allowlist, I2CP Encrypted LeaseSet, I2CP session options and two-way allowlist in both images, CBOR, control channel, I2CP over a Unix socket, events, LeaseSet limits, datagram sender, LeaseSet static key, stripped surfaces; LeaseSet verify of the base, open hash, tunnel build path, queue wait, `netdb` and the hidden router in both images; transit, log stop and embedded router in both images; F-7 surface check in both images)
- V3 — no `No rule to make target`
- V4 — `Applying:` count equals N
- V5 — every patched source file compiled
- V6 — hook symbols (`0003`, `0005`, `0042`) absent in the regular build, present in the test-hook build
- V7 — each stand mode's server identity matches its `srv.log` (ADR-018 modes, `ctl2`, `e2`, `e4`, `e6`, `dg1`, `e10`, `apb` and `nh1`: the store hash derived from `srv.keys` matches the F-12 accept line)
- V8 — each stand mode of the part (`E1_PART`, `scripts/e1-parts.txt`) has exactly one passing run with its required marker lines and no FAIL line, and at most one kept failed attempt `failed-<mode>-<UTC>/` (one retry inside the part, at most two per part); each part writes `result-part<N>.txt` with `e1_passed_on_retry: <modes|none>`
- V9 — job `f10`: the Android library built from the pinned, checksummed sources, its checks A1–A8 passed (one `OK:` line each) ([criteria](../docs/plans/f10-test-matrix.md))
- V10 — job `f10`: the Linux `i2pd` and the Android library each built twice under different conditions, identical (R1–R3)

A workflow that is green while a validator fails is recorded as `invalid`.

## F-4 allowlist configuration

```ini
# I2CP session options (patch 0006; the INIM path) or a tunnels.conf section
inim.allowlist = true
inim.allowlist.key.000 = <sender ECIES-X25519 static public key, base64, 32 bytes>
inim.allowlist.key.001 = ...
```

Default is off (upstream behaviour). A value that is not 32 non-zero bytes is
ignored and logged without the value; that sender stays refused. Runtime
changes go through the control channel (F-8): `allowlist.set`,
`allowlist.add`, `allowlist.remove`.

## F-8: I2CP and the control channel on local sockets

```ini
i2cp.enabled = true
i2cp.unixsocket = /run/user/1000/inim/i2cp.sock     # no TCP listener then
inim.control.unixsocket = /run/user/1000/inim/ctl.sock
# i2cp.tcp = true      # the stock TCP listener (i2cp.address:i2cp.port); off by default
```

Both socket files are created with mode `0600`; the router accepts only
connections from its own uid. An embedded router takes `socketpair` ends
through `I2CPServer::AdoptSocket` and `InimControlServer::AdoptSocket`
instead. Protocol: [f8-control-channel.md](../docs/plans/f8-control-channel.md).

## F-10: the embedded router and the Android library

```c
#include "InimEmbed.h"   /* libi2pdembed.a on Linux; libinim_i2pd.so on Android */
const char * opts[] = { "--log=file", "--logfile=/data/.../router.log", "--netid=2" };
char err[256];
if (inim_router_start ("/data/.../router", 3, opts, err, sizeof err) != 0) { /* err says why */ }
int i2cp = inim_router_i2cp_connect ();     /* one end of a socketpair; close () ends it */
int ctl  = inim_router_control_connect ();  /* the control channel, same framing as F-8 */
inim_router_set_online (0);                 /* the platform's view of the network */
inim_router_stop ();                        /* closes both; one start per process */
```

No listener of any kind besides the router's own transports. The datadir holds
the router's state and `certificates/`. Android library, from the patched tree:
`ANDROID_NDK_HOME=<NDK 29.0.14206865> bash ../i2pd-fork/scripts/build-android.sh <out>`
→ `<out>/arm64-v8a/libinim_i2pd.so`, `InimEmbed.h`, `SHA256SUMS`. Reproducibility:
`bash ../i2pd-fork/scripts/f10-repro-check.sh <work> [linux|android|all]`.
Design and limits: [f10-embedded-android.md](../docs/plans/f10-embedded-android.md).

## F-9: Datagram2/3 sender check

```ini
# I2CP session option (CreateSession), next to inim.allowlist and inim.requireClientAuthLeaseSet
inim.requireDatagramSender = true
```

With it, a Datagram2 (protocol 19) or Datagram3 (20) reaches the client only
if its claimed sender is proven: the router holds that identity's LeaseSet and
it lists the static key of the ratchet session the message came through, or
(Datagram2 only, no binding possible) the signature over this Destination's
hash verifies. The payload must be one gzip member with FLG = 0. Other
protocols pass unchanged. Drops send nothing back; totals in at most one
`I2CP: F-9: datagram sender check dropped …` line per 60 s. The largest
`SendMessage` payload is 62 686 bytes. Contract for the core:
[f9-datagrams.md §3](../docs/plans/f9-datagrams.md#3-contract-for-the-core-proposed-710--adr-002-at-the-next-spec-revision).

## F-12: an Encrypted LeaseSet2 built by the client (ADR-018)

The core answers every RequestVariableLeaseSet (within 10 s, or the router ends
the session), and republishes on its own whenever the client list changes or a
new UTC day begins, with a CreateLeaseSet2 of store type 5:

- inner standard LS2 signed with the Destination key, flag published-encrypted,
  the router's leases, the session's ECIES-X25519 key;
- DH client auth: the contacts, **the session's own X25519 LeaseSet key (self
  entry)** and padding entries, in random order;
- `published` strictly increasing; expiry no later than the next 00:00 UTC;
- the X25519 private key in the CreateLeaseSet2 key list.

Session option `inim.requireClientAuthLeaseSet = true` makes the router refuse
any other LeaseSet from that session. A refused LeaseSet is never published;
the router logs `I2CP: F-12: ... refused, not published: <reason>`.

## Test-only key-ring preload

The preload file contains client-auth private keys. Use it only on the E-1 test
network. Strict parsing: any broken or wrong-length base64 value invalidates the
whole entry; one summary log line, no key material. The decoded key copy and the
parsed tree are not zeroized after loading — acceptable for test code only.

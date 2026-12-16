# E-7 — restart persistence of the Destination and of the authorization (design)

Spec v0.12 Appendix C, E-7: "Router/core restart persistence of Destination +
authorization — No key regeneration". Register AC-P1-E07. This plan checks
the router's side of every restart claim of the specification on the stand,
in one stand mode, `e7`. No router change is needed: the research found no
gap (§2).

- **Criteria:** [`e7-test-matrix.md`](e7-test-matrix.md), fixed before the
  first CI run. **Results:** [`e7-results.md`](e7-results.md).
- **Lane:** L2 (stand mode `e7`); no fork patch.
- **CI:** part 4 of the `e1` job, after `e5` ([ci-e1-parts.md](ci-e1-parts.md)).

## 1. What the specification claims

| # | Claim | Where |
|---|---|---|
| K1 | "Handle process death, router restart, network changes and reboot without regenerating Destination keys"; "Identity, Destination, credentials and MLS state survive normal restarts" | §10.1, §15.3 item 6, App. C E-7 |
| K2 | The profile's LeaseSet encryption key(s) are generated and stored by the core and handed to the router in CreateLeaseSet2; "not left to the router's temporary-key file (`destinations/<b32>.<type>.dat`), which a router data reset regenerates" | §9.3, §6.5 note |
| K3 | Credentials (key ring) are stored by the core, encrypted, never logged; the allowlist is turned on when the core creates the session (ADR-018 C-4); a revocation is persisted by the core (§7.9 step 5) — E-5 left "restart persistence of revocations" to E-7 | §9.3, §7.9, ADR-018 C-4, [e5-revoke.md](e5-revoke.md) §6 |
| K4 | "i2pd restart / core restart — Destination, auth, MLS, outbox recover" (product level, AC-T-11, Phase 4/5); the router part: after each restart the core can open the session again at once, and delivery resumes | §15.1, §15.3 item 5 |

The core's own part — its database, the MLS state, the outbox, the
revocation table, crash recovery — is core work (Phase 4/5: AC-T-11, §9.4,
§9.5). E-7 is the router's part: what the router keeps, what it forgets, and
what the core must give it again.

## 2. What the router does — read from the code (fork `0001–0021`)

| Fact | Code |
|---|---|
| An I2CP session's destination never writes its keys. Only a tunnels.conf destination (`ClientDestination`) persists its LeaseSet encryption keys (`PersistTemporaryKeys` → `destinations/<b32>.<type>.dat`); `I2CPDestination` takes them from each CreateLeaseSet2. INIM has no tunnels.conf destination (F-7: tunnels.conf only in test images, none configured). | `ClientDestination::ClientDestination`, `I2CPDestination` |
| The only other per-destination file is `tags/<ident>.tags`: on stop a destination saves its incoming **ElGamal/AES** session tags. ECIES-X25519 ratchet sessions are never written; INIM's sessions are ECIES only (B-02), so nothing is written. | `GarlicDestination::SaveTags`, `LoadTags` |
| The key ring (F-1) and the allowlist (F-4) are members of the destination: they live and die with the session. The allowlist options (`inim.allowlist`, `inim.allowlist.key.nnn`) are read in the destination's constructor (patch 0006), before it starts, so they are in force before its first LeaseSet exists: no window without them. | `LeaseSetDestination::ReadAllowlist`, `m_KeyRing` |
| The end of the I2CP connection (EOF, no DestroySession) ends the session at once: `Terminate` stops the destination and removes the session, so a new CreateSession with the same Destination is not a duplicate. | `I2CPSession::Terminate`, `CreateSessionMessageHandler` (`FindSessionByIdentHash`) |
| The router's own keys (`router.keys`, `ntcp2.keys`) are created once and loaded at every start. A deleted data dir gives a new router identity; the Destination does not depend on it. | `RouterContext::Init`, `Load` |
| SIGTERM stops the router at once and cleanly; SIGINT waits up to 10 min for transit tunnels (graceful shutdown). The embedded router (F-10) stops through `inim_router_stop`, the same clean stop. A crash leaves the Unix sockets behind; the next start replaces a socket nobody listens on (patch 0008/0015). | `UnixDaemon.cpp` signal handler, `UnixSocketPathError`, `ListenUnixSocket` |
| After a restart the side that kept running still holds a ratchet session keyed by the restarted side's static key, and its messages go to the restarted side's old tunnels or fail there. A New Session from the restarted side replaces that session only if it is older than 120 s (`ECIESX25519_RESTART_TIMEOUT`); otherwise "already exists" and it is kept. The session that kept running starts a new one by itself after receiving nothing for 90 s (`ECIESX25519_INACTIVITY_TIMEOUT`), through its cached LeaseSet of the restarted side, whose leases are dead until that copy expires (≤ 10 min). | `GarlicDestination::AddECIESx25519Session`, `CanBeRestarted`, `IsInactive`, `GetRoutingSession` |

So the router keeps nothing of a Destination: every key and every
authorization comes from the core at each session creation. What E-7 must
show is that this holds on two routers through each kind of restart, that
nothing is regenerated, that the core's state alone decides the
authorization afterwards (a revoked contact stays revoked), and how long the
two sides take to talk again.

## 3. Stand mode `e7`

Four routers as always (`ff1`, `ff2`, `srv`, `cli`), I2CP and the control
channel over Unix sockets, no test hooks. The probe is the core: it holds
every key and the authorization state and gives them to the routers again
after each restart. `e1-stand.sh` gets `halt <router> term|kill` (stop one
router and wait until it is gone) and `relaunch <router>` (start it again with
the same config and data dir, its log appended).

| | Router | LeaseSet lists | Allowlist (session options) | Key ring |
|---|---|---|---|---|
| **S** (`srv.keys`) | srv | C1, C2 | C1, C2 → after step 1: C2 | C1, C2 → after step 1: C2 |
| **C1** | cli | S | S | S |
| **C2** | cli | S | S | S |

C1, C2 and S each send one numbered datagram a second (C1 → S, C2 → S,
S → C2) from the baseline to the end; every datagram carries its sender,
number and send time. A session that a restart ended sends again only after
it resolved its peer's b33 (spec §7.10; [results](e7-results.md), finding 3).

Every owner's tunnels run through the two floodfills only (`explicitPeers`,
two hops), never through srv or cli, which the mode restarts. On four routers
a restarted router is otherwise a hop of most tunnels, and the stand then
measures its own peer selection, not the restart ([results](e7-results.md), findings 1 and 2). On
the real network a restarted router is one peer among thousands.

**Sequence.** Baseline (two-way C1↔S, C2↔S) → **step 1**: C1 leaves S's
allowlist (`allowlist.remove`, the core's revocation); S's LeaseSet still
lists C1, so C1 keeps a valid path to S and only the allowlist refuses it →
five restarts, each at least 130 s after the sessions of the previous one
started (older than the 120 s restart rule, so every phase measures the
same rule):

| Phase | What restarts | How |
|---|---|---|
| `core` | the core of S | the probe closes S's I2CP and control connections without DestroySession; srv keeps running |
| `term` | srv | SIGTERM (clean stop), relaunch |
| `kill` | srv | SIGKILL (crash; the Unix sockets stay behind), relaunch |
| `cli` | cli (C1, C2) | SIGTERM, relaunch |
| `reset` | srv | SIGTERM, data dir deleted, relaunch: a new router identity |

After each restart the probe (the core) creates the restarted owners again
with its current options (S: allowlist C2; C1, C2: allowlist S), reads their
allowlist over the control channel before anything else, checks that the
restarted side's lookup of its peer fails before the key ring is given again
and works after it, and gives the key ring. C1 then finds S with a fresh
session (empty cache) and keeps sending. After every router stop, before
the relaunch, the probe reads that router's data dir: the files under
`destinations/` and `tags/`, and every file searched for the 12 Destination
secrets (S's, C1's and C2's signing and identity-encryption private keys,
LeaseSet keys and client-auth keys); the routers' own key files are compared
before and after.

**Measured** (facts, not criteria): the time the router takes to drop a
crashed core's session; each router's stop time; the time until its I2CP
socket answers again; from each restart to the first datagram delivered in
each direction; S's `not_allowlisted` count from C1.

The mode takes about 20 minutes with the stand start (18.5 in the last local run), most of it the 130 s waits.

## 4. Not covered

- The core's persistence: its database, MLS state, outbox, revocation table,
  crash recovery (Phase 4/5; AC-T-11, §9.4, §9.5).
- A restart within 120 s of a session's start: the peer keeps its old
  session ("already exists") and the two talk again only after its 90 s
  inactivity restart — read from the code (§2), not run; the core's retry
  timing (Phase 4) must allow for it.
- A side that never sends after a restart (only the other side does): the
  other side's new session goes through its cached LeaseSet of the restarted
  side, whose leases are dead until the copy expires (≤ 10 min) — read from
  the code, not run; INIM's outbox retries and ACKs make the restarted side
  send.
- Reboot, network changes and Android's process death (E-8, Phase 4 with the
  embedded router); the real network (Phase 4).

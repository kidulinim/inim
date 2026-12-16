# E-7 — results

Design [`e7-restart.md`](e7-restart.md), criteria
[`e7-test-matrix.md`](e7-test-matrix.md) (fixed before the first CI run).
Register AC-P1-E07.

**Status: IMPLEMENTED — VERIFICATION PENDING** (CI run of record to come).
Locally every row passes on fork `0001–0021` (run 3 below), and in the first
CI run (below, "CI"). No router change.

## Answer

A restart of the core, a clean stop or a crash of either router, and a router
data reset regenerate no key of a Destination, because the router never held
one: after each restart the same Destination came back from the core's keys,
with the same LeaseSet key, the same store hash and identity, and the router's
data dir held none of the 12 Destination secrets and no per-destination file.
The authorization after a restart is exactly what the core gives the session
again — the allowlist from the session options is in force from its creation,
the key ring is empty (lookups fail closed) until the core sets it, and a
contact revoked before the restarts stays refused. Delivery resumed both ways
10–54 s after each restart.

## Stand mode `e7`, local, fork `0001–0021`

Three local runs on 2026-12-16 (two cores, test-hook build). Run 3
(16:32–16:50 UTC, 18.5 minutes with the stand start) is on the code that is
delivered: every row OK, V7 ok, secret scan clean, the V8 markers present.
Runs 1 and 2 ran before the changes listed in the matrix ("Changes before the
first CI run"); their findings are below.

| Row | Result (run 3) |
|---|---|
| 0 | no test hooks configured |
| C0 | S, C1, C2 created at the first attempt, accepted, on both floodfills; allowlists from the session options (S 2 keys, C1 and C2 1 each); key rings both ways; two-way baseline for C1 and C2 |
| 1 | `allowlist.remove` C1: allowed 1, revoked 1, S's sessions 2 → 1 |
| 2 | `core`: `unknown_dest` 1 ms after the connections closed; stops: srv SIGTERM 738 ms, srv SIGKILL 4 ms, cli SIGTERM 634 ms, srv SIGTERM before the reset 107 ms; each relaunched router's I2CP answered in 0.2 s; every restarted owner created at the first attempt |
| 3 | every restarted owner's LeaseSet accepted under its store hash, on both floodfills, S's verified, in all five phases; the restarted side's lookup after the key ring and C1's fresh lookup of S returned the identities from before |
| 4 | after each stop the data dir held 6–7 files (`router.keys`, `ntcp2.keys`, `router.info`, the netDb), none under `destinations/` or `tags/`, none containing a Destination secret; router keys unchanged by `term`, `kill`, `cli`; new after `reset` |
| 5 | in all five phases: allowlist on with 1 key right after creation; the lookup before the key ring `result=1` with `F-1: no key ring entry`, after it `result=0` |
| 6 | C1 resolved S after every restart and sent 21–30 datagrams per phase (732 in all); none reached S after step 1; S counted 21 (srv phases) and 151 (`cli`) `not_allowlisted` |
| 7 | S's and C2's datagrams passed each other's allowlist from before the restarts in all five phases; C2's `not_allowlisted` 0 |
| 8 | both directions delivered again within 180 s: see the table below |

### Measured

| Phase | C2 → S | S → C2 | Restart |
|---|---|---|---|
| `core` (S's core crashes) | 44.9 s | 43.9 s | router dropped the session in 1 ms |
| `term` (srv SIGTERM) | 54.0 s | 53.0 s | stop 738 ms |
| `kill` (srv SIGKILL) | 44.2 s | 43.2 s | stop 4 ms; stale sockets replaced |
| `cli` (cli SIGTERM) | 9.8 s | 10.8 s | stop 634 ms |
| `reset` (srv data dir deleted) | 33.3 s | 32.3 s | new router identity |

Times are from the restart to the first datagram delivered after it. They are
dominated by the restarted side's new tunnels, LeaseSet publication and the
probe's lookup before it sends: with the restarted side the first to send, its
New Session replaces the old session at once (both sessions were older than
120 s, design §2). Earlier runs (other tunnel settings): 20–79 s.

## CI

**Run 49859543370** on `fa2ab34` (in `main`), 2026-12-16, part 4: `e5` and
`e7` green, every `e7` row OK, V1–V8 ok
(`runs/fa2ab34…/e1/49859543370-1/e7-20261216T175640Z`). Delivery again
(C2 → S / S → C2): `core` 30.7 / 29.7 s, `term` 59.2 / 58.2 s, `kill`
58.1 / 57.1 s, `cli` 48.6 / 49.6 s, `reset` 63.8 / 62.8 s; stops: SIGTERM
417–932 ms, SIGKILL 2 ms. The run as a whole is red (part 5 stopped at the
stock i2pd build, [e9-results.md](e9-results.md)), so it is not the run of
record; the next all-green run is.

## Findings

1. **A restarted router among four is unusable for tunnels for 8 minutes**
   (run 1, phase `cli`). srv saw cli refuse a connection during cli's restart
   and marked it unreachable for 480 s (`PEER_PROFILE_UNREACHABLE_INTERVAL`).
   S's three-hop tunnels needed cli (the only other non-floodfill), so S
   built almost none; its datagrams to C2 did not arrive in 300 s. Meanwhile
   C2's New Sessions reached S and the first replaced S's old session; every
   later one was refused as "already exists": S's responder session restarts
   its 120 s clock with each New Session Reply it sends
   (`ECIESX25519AEADRatchetSession::NewSessionReplyMessage` sets
   `m_SessionCreatedTimestamp`), so while its replies are lost it never ages.
   The pair converges as soon as one reply gets through. A stand artefact —
   on the real network a restarted peer is one of thousands — but the
   mechanism is real: the core must not read "already exists" or a failed
   send after a peer's restart as a refusal; its retries (Phase 4) cover it.
   E-7 now keeps every owner's tunnels on the floodfills (`explicitPeers`,
   two hops).
2. **After a router data reset the others keep choosing its old identity**
   (run 2, phase `reset`): cli tried to build through srv's old identity (the
   same address, a new static key: the NTCP2 handshake ends with EOF), C2's
   LeaseSet stayed at one lease and C2's datagrams did not reach S within
   300 s. Same remedy, same reason.
3. **A send before the contact is resolved again shows the contact's identity
   hash to the floodfills** (run 1). After S's restarts the probe sent to C2
   before looking up C2's b33 again: S's empty LeaseSet cache made the router
   look up C2's plain identity hash at the floodfills, one `DatabaseLookup`
   per send (`I2CPDestination::SendMsgTo` → `RequestDestination(ident)`;
   srv.log: `DatabaseLookup for G-kNpb…` = C2's identity hash, every second,
   `num=0` replies). An Encrypted LeaseSet is never found that way (spec
   §7.10 already requires the core to resolve b33 first), and the lookups
   reveal which identity is being looked for — what the blinded, daily
   rotating store hash hides. **Recommendation:** spec §7.10 gives the
   privacy reason next to the functional one, and the Phase 4 binding
   resolves every contact's b33 after each session (re)creation before the
   first send (a test that no lookup of a contact's identity hash reaches a
   floodfill). A router-side refusal of that lookup for sessions with
   `inim.requireClientAuthLeaseSet` would make it fail closed; it belongs to
   the same Phase 4 work (L1), not to Phase 1: the core rule exists and E-7
   needs no router change.
4. The router writes nothing for an I2CP destination at any stop (row 4):
   `tags/` stays empty because INIM's sessions are ECIES only, and no
   `destinations/` file exists because only tunnels.conf destinations persist
   keys (design §2). A router data reset therefore changes only the router's
   identity (row 4, `reset`); the Destination and its LeaseSet key, held by
   the core (spec §9.3), are untouched — the case the specification gives as
   the reason the core holds the LeaseSet key.

## Not covered

As the design §4: the core's own persistence (Phase 4/5), a restart within
120 s of a session's start, a side that never sends after a restart, reboot
and Android process death, the real network.

## Evidence

- Local: run 3, `e7-20261216T163201Z` (rows above).
- CI: run 49859543370, part 4 (every row OK; the run is red because of part
  5); the run of record to come.

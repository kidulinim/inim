# E-7 — results

Design [`e7-restart.md`](e7-restart.md), criteria
[`e7-test-matrix.md`](e7-test-matrix.md) (fixed before the first CI run).
Register AC-P1-E07.

**Status: COMPLETE** — verified by CI run of record
[49882418809](https://github.com/kidulinim/inim/actions/runs/49882418809)
(commit `01eec66` in `main`, part 4: every row OK, V1–V8 ok). No router
change.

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
25–56 s after each restart in the run of record (10–54 s locally).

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

**Run of record 49882418809** on `01eec66` (in `main`), 2026-12-16, part 4
(`e5`, `e7`; 36 minutes): every `e7` row OK, V7 ok, secret scan clean, V8
markers present (`runs/01eec66…/e1/49882418809-1/e7-20261216T195212Z`).

| Phase | C2 → S | S → C2 | Stop |
|---|---|---|---|
| `core` | 55.2 s | 54.2 s | the router dropped S's session 1 ms after the connections closed |
| `term` | 26.2 s | 25.2 s | 522 ms |
| `kill` | 49.5 s | 48.5 s | 3 ms |
| `cli` | ≈ 41 s by srv.log (the probe printed 1.0 s, see below) | 42.0 s | 732 ms |
| `reset` | 40.7 s | 39.7 s | 523 ms; new router identity |

Each relaunched router's I2CP answered in 0.2 s; every restarted owner was
created at the first attempt, its LeaseSet accepted under the same store
hash on both floodfills; after each stop the data dir held 6–7 files, none
under `destinations/` or `tags/`, no Destination secret. C1 sent 22–31
datagrams per phase after its revocation (737 in all): none reached S, which
counted 21 per srv phase and 151 in phase `cli` as `not_allowlisted`; C2's
`not_allowlisted` 0.

**Phase `cli`, C2 → S.** The probe takes the first datagram S receives after
the restart, also one sent before it. In phase `cli` S stays up, and a
datagram the old C2 sent just before cli stopped reached S 1.0 s after the
restart. srv.log has the restarted C2's first New Session at S at 20:07:10
(`Destination: Remote LeaseSet updated`, then `... already exists` for the
next one), 40–41 s after the restart (20:06:29.7); S → C2 took 42.0 s. Both
directions were delivered again within 180 s, so row 8 holds. In the srv
phases S's router or session is gone, so nothing sent before the restart
reaches S; S's own datagrams from before the stop could still reach C2, but
the S → C2 times (25–54 s) show none did. Local run 3's `cli` value (9.8 s)
may be the same effect. The next stand patch counts only datagrams sent after
the restart (each payload carries its send time) (finding 5).

Other modes of the run: all passed; `lsq1` (part 2) passed on retry — failed
attempt `failed-lsq1-20261216T202210Z/`, rows 1–2, as in the previous run of
record (E-5, 49534927143). Two runs of record in a row make it a finding
([ci-e1-parts.md](ci-e1-parts.md), "Close-out"): investigated, the cause is
the test's timing, the router's queueing works; owner decision 2026-12-17:
lsq1's rows 1–2 get a new procedure in the next stand patch
([i2cp-ls-update.md](i2cp-ls-update.md)).

Earlier: run 49859543370 on `fa2ab34`, part 4 green with every `e7` row OK
(delivery again 30–64 s); red because of part 5 ([e9-results.md](e9-results.md)).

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
   needs no router change. **Closed on the router 2026-12-24** by fork patch
   `0026`: no session asks for a contact by its identity hash
   ([f13-netdb.md](f13-netdb.md) §4, stand mode `nh1`).
4. The router writes nothing for an I2CP destination at any stop (row 4):
   `tags/` stays empty because INIM's sessions are ECIES only, and no
   `destinations/` file exists because only tunnels.conf destinations persist
   keys (design §2). A router data reset therefore changes only the router's
   identity (row 4, `reset`); the Destination and its LeaseSet key, held by
   the core (spec §9.3), are untouched — the case the specification gives as
   the reason the core holds the LeaseSet key.
5. **The probe's delivery time counts a datagram in flight at the restart**
   (run of record, phase `cli`): see "CI". The criterion holds by srv.log.
   Fixed in the stand patch of 2026-12-17: row 8's times count only
   datagrams sent after `t_r` (the payload's send time), and `e7_delivery`
   prints how many datagrams sent before the restart arrived after it
   (`sent_before_restart_c2_to_s`, `sent_before_restart_s_to_c2`). Local run
   `e7-20261217T051800Z`: every row OK, delivery again 19–35 s (`core`
   20.1 / 19.1, `term` 35.2 / 34.2, `kill` 30.2 / 29.2, `cli` 25.4 / 26.4,
   `reset` 31.8 / 30.8 s); no datagram was in flight at a restart in that
   run (both counts 0 in every phase). Verified by CI run of record
   [49987462847](https://github.com/kidulinim/inim/actions/runs/49987462847) (commit `029c8b1`,
   part 4): every row OK, delivery again 30–53 s (`core` 35.9 / 34.9,
   `term` 33.8 / 32.8, `kill` 39.3 / 38.3, `cli` 51.6 / 52.6, `reset`
   31.3 / 30.3 s), no datagram sent before a restart arrived after it.
6. **A sender that resolved its peer once goes silent when the peer's
   LeaseSet changes at the wrong moment** (CI run 51442117169 on `398e076`,
   first attempt of `e7`, row 8 before phase `cli`: C2 → S 19 of the last 20
   seconds, S → C2 none; the second attempt passed). After the `kill` restart
   S got C2's LeaseSet from a floodfill at 22:09:31, the one published at
   22:00:21; C2 replaced it at 22:09:37; S's New Session reached C2 at
   22:09:54. A session opened by the peer starts as "the peer has our
   LeaseSet" (`attachLeaseSetNS` false, the same in i2pd 2.61.0 and 3.0), so
   C2 did not send S the new one, and S's copy ended at 22:10:21. From then
   on S asked the floodfills for C2's plain identity hash, 214 times, which
   finds no Encrypted LeaseSet (finding 3). Not a fault of a fork patch, and
   INIM's transport is not affected: it asks for the b33 before every
   datagram (ADR-025), so the router fetches the next LeaseSet by its store
   hash. The probe asked once per phase; now it asks before every datagram,
   as the transport does. No criterion changed.
   What stays open is finding 3's other half, on the router: in the last 5 s
   of a cached LeaseSet `FindLeaseSet` refreshes it by the plain hash, also
   for a send that was resolved a moment before. Fork patch `0026`
   (2026-12-24) refuses that lookup and refreshes by the store hash
   ([f13-netdb.md](f13-netdb.md) §4).

## Not covered

As the design §4: the core's own persistence (Phase 4/5), a restart within
120 s of a session's start, a side that never sends after a restart, reboot
and Android process death, the real network.

## Evidence

- CI run of record 49882418809 on `01eec66`, part 4:
  `runs/01eec66…/e1/49882418809-1/e7-20261216T195212Z/` (`e7.txt`, router
  logs).
- Earlier CI run 49859543370 on `fa2ab34`, part 4 (every row OK; the run red
  because of part 5).
- Local: run 3, `e7-20261216T163201Z` (rows above); after the measurement
  fix, `e7-20261217T051800Z` (finding 5).

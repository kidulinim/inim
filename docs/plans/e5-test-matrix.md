# E-5 test matrix — runtime revoke, patch 0021, stand mode `e5`

Criteria are fixed before the first CI run and not revised after it without an
owner decision (same rule as E-1…E-10, Appendix B). Written on 2026-12-15
together with the code that checks them.

- **Spec:** v0.12 Appendix C E-5 ("Runtime revoke: time to effect, cached
  LeaseSet, active sessions — Matches §7.9 claims or the claims are
  corrected"); §7.9 B; ADR-018 C-6; §15.1 rows "Revoke with an established
  two-way session", "Other contacts after revoke". Register: AC-P1-E05, and
  the F-4 amendment (AC-P1-F04).
- **Design:** [`e5-revoke.md`](e5-revoke.md) (claims K1–K8, the gap, patch
  `0021`). **Results:** [`e5-results.md`](e5-results.md).
- **Lanes:** L1 fork patch `0021`; L2 stand mode `e5`.

## Unit rows (patch `0021`)

`test-allowlist-outbound` (new), built and run in both images by the build
job; V2 requires `test-allowlist-outbound: all checks passed` twice. Real
ECIES-X25519 messages between in-process destinations, as `test-allowlist`.

| Row | Criterion |
|---|---|
| O1 | Allowlist off: `GetRoutingSession` to a destination whose key is on no list gives a session (stock). |
| O2 | Allowlist on: an allowlisted destination gets a session; a non-allowlisted one gets none, no session is added, and the refusal is counted. |
| O3 | A session established by the peer's New Session (allowlisted), then the key removed: `GetRoutingSession` to that peer gives none. |
| O4 | The owner's New Session to an allowlisted peer, the peer answers with its New Session Reply, the owner removes the key before the reply arrives: the reply is dropped (no session added, no clove delivered, `not_allowlisted` + 1). The same without the removal: the session is established and the clove delivered. |
| O5 | A session established while the allowlist was off, then the allowlist turned on without that key: the session is not revoked (unchanged), and `GetRoutingSession` to that peer gives none. |
| O6 | Allowlist on: a destination without an ECIES-X25519 key (ElGamal) gets no session; allowlist off: it gets an ElGamal/AES session (stock). |
| O7 | Allowlist on: a router (not a destination) still gets its session (router-bound messages unchanged). |

`test-allowlist` (F-4) and `test-control` (F-8) run unchanged.

## Stand rows (`e1-run.sh e5`)

Every row prints `OK(e5): <row>:` or `FAIL(e5): <row>:`; a FAIL row fails the
mode. The rows are decided by `i2pd-fork/scripts/e5-verdict.py` from the
probe's facts (`e5_*` lines of `e5.txt`) and the routers' logs; a missing
fact is a FAIL. `t_a` is the time the `allowlist.remove` answer arrived.
Every datagram carries its sender, number and send time, so "sent after"
is read from the datagram itself. A session that restarts by itself (no
traffic received for 90 s, `session_down` reason `replaced` or `expired`) is
normal and not a criterion; only `revoked` is.

| Row | Claim | Criterion |
|---|---|---|
| 0 | — | No test hooks configured (no `inim.test.*` in srv's or cli's `i2pd.conf`) |
| C0 | — | S's Encrypted LS2 accepted, its first F-12 accept line the first in srv.log, its store hash on both floodfills; C1, C2, C3 accepted, their store hashes on both floodfills; over srv's control channel `allowlist.set` true, `allowlist.add` of the three static keys (`allowed=3`), three `keyring.set` and `subscribe` all `ok`; over cli's, the three `keyring.set` `ok` |
| 1 | baseline | Each Ci resolves S's b33 to S's identity and S resolves each Ci's b33 to Ci's identity; each Ci's ping reaches S and S's pong reaches Ci (one retry each); S's `status` shows `ecies_sessions` = 3 within 180 s |
| 2 | K1 | Step 2: S republishes without K1 and K3 (published T2; every later LeaseSet of S lists K2 only). srv.log has an F-12 accept line with published T2; S's events `leaseset_published` and `leaseset_verified` with `published` ≥ T2 (ADR-018 C-6) arrive within 180 s of the republish; each floodfill log has `NetDb: LeaseSet2 updated: <S's store hash>` at or after the T2 accept line's second, within 180 s |
| 3 | K2 | Until step 3, removal from the LeaseSet alone does not stop a live contact: at least 3 datagrams of C1 and 3 of C3 sent after `leaseset_verified` (row 2) and before `t_a` reach S, and no `session_down` with reason `revoked` for C1's or C3's static key arrives before `t_a` |
| 4 | K3, K5, K8 | Step 3: `allowlist.remove` [C1's key] → `ok`, `allowed=2`, `revoked=1`, `ecies_sessions` [3, 2]; a `session_down` event for C1's key with reason `revoked` within 5 s; to the end of the mode S receives **no** datagram of C1 sent at or after `t_a` (C1 keeps sending one per second) |
| 5 | K5, K8 (`0021`) | At least 125 s after C1's baseline ping reached S, S sends one datagram to C1's identity (S holds C1's LeaseSet): its final `MessageStatus` is 5 within 30 s; C1 receives nothing within 30 s; srv.log has `Garlic: F-4 outbound session to a non-allowlisted key refused` after the send; no `session_up` event for C1's key after `t_a` |
| 6 | K4 | Step 4: `keyring.remove` [C1's blinded identity] on srv → `ok`, `removed=true`; srv.log has `Key ring entry removed for <C1's blinded identity> (LeaseSet cache evicted`; S's next datagram to C1's identity gets final `MessageStatus` 21 (`NoLeaseSet`) within 45 s and C1 receives nothing within 30 s after that |
| 7 | K2, K6 | C1's own session resolves S's b33 right after step 3: `result=0` and S's identity (its cached copy). At the bound — the latest expiry among the LeaseSets S built before `t_a`, plus 75 s (one cleanup period, 44 + 29 s, + 2 s) — C1 resolves again: `result=1`, and cli.log has `Client cookie DH not found` at or after that resolve |
| 8 | K1, K5 | R1 (credential K1) and R3 (K3), fresh sessions created after `leaseset_verified` (row 2): each resolve gets `result=1`, with `Client cookie DH not found` in cli.log at or after it |
| 9 | K2 | C3, removed from the LeaseSet only: at least 3 of its datagrams sent after `t_a` reach S; no `session_down` with reason `revoked` for C3's key during the mode; S's datagram to C3 after step 4 gets final `MessageStatus` 4 and C3 receives it within 30 s |
| 10 | K7 | C2, the control: no `session_down` with reason `revoked` for C2's key during the mode; at least 95 % of C2's datagrams sent from the moment S held the three sessions (row 1) until step 4 reach S; R2 (K2), created after `leaseset_verified` (row 2), resolves to S's identity; S's datagram to C2 after step 4 gets final `MessageStatus` 4 and C2 receives it within 30 s |
| 11 | K5 | By the end of the mode S's `status` has `drops.not_allowlisted` ≥ 1 (C1's next New Session refused) and `allowlist.keys` = 2 |

**Measured, not criteria** (printed as `e5_time` facts, written into the
results): republish → F-12 accept, → `leaseset_published`, →
`leaseset_verified`, → each floodfill's `LeaseSet2 updated`; the
`allowlist.remove` round trip; C1's last delivered datagram against `t_a`;
C1's resolves polled every 20 s from 40 s before its copy's earliest expiry
(the moment its cache stops answering); the `AEAD verification failed` lines
C1's old session causes at srv after `t_a`.

V7 (srv's store hash: S's accept line) and the secret scan run as for every
mode; V8 requires `OK(V7)`, `OK(e5): 0:`, `OK(e5): C0:`, `OK(e5): 1:` …
`OK(e5): 11:` and `DONE (e5: facts recorded`.

## Changes before the first CI run

- 2026-12-15, after the second local run (on `0001–0020`, under CPU load
  from a parallel build): S's sessions with C1 and C2 expired (`session_down`
  reason `expired`) because nothing was sent on them for about a minute after
  the baseline pong, and their contacts could not use them until they
  restarted them. Each Ci's numbered datagrams now start right after its own
  baseline exchange (not after all three), and step 2 waits until S's
  `status` shows the three sessions (row 1, at most 180 s); row 10's window
  starts there. The criteria of rows 1 and 10 were reworded accordingly.
- 2026-12-15, after the third local run (on `0001–0020`): `e5-verdict.py`
  read row 3 as "C1 has exactly one revoke", which fails when step 4 revokes
  the session a re-opened gap left behind. It now counts revokes before the
  removal, as the criterion says (text unchanged).

## Before `0021`

On the `0001–0020` binary row 5 FAILs (the owner's datagram is delivered,
`MessageStatus` 4), and with it row 4 (C1's session is older than 120 s, so
its reply on the re-opened session reaches S). Every other row passes.
Recorded in the results, not part of CI.

## Run-level

- The CI run of record has `e5` in part 4 (new) and every mode of every part green;
  build V1–V6 with 21 patches; `test-allowlist-outbound` in both images.
- Regression: every other mode passes unchanged (with the allowlist off,
  `0021` changes nothing; `f4*`, `ctl2`, `elsdeny` and `elsrevoke` run with
  it on).

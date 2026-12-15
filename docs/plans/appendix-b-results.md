# Appendix B results — rows B-01 … B-07, patch 0020, stand mode `apb`

**Verdict: PASSED.** CI run of record 49414963486 on commit `9860baa`: build V1-V6 ok (20 patches, `test-i2cp-session-options` in both images), `e1` parts 1-3 green (30 modes), `apb` rows 0-12 OK; the local runs agreed.

On the local runs with fork patches
`0001–0020` every unit row and every stand row passed. On `0001–0019` the rows
of the two gaps failed, as expected: a session without the require option was
created, a reconfigure made a private session public and its ordinary
LeaseSet reached the floodfills, and a PSK LeaseSet keyed with the session's
own key was accepted and published.

- **Criteria:** [`appendix-b-test-matrix.md`](appendix-b-test-matrix.md),
  fixed before the first CI run. **Design:** [`appendix-b.md`](appendix-b.md).
- **Register:** AC-P1-B01 … AC-P1-B07. **Lanes:** L1 (patch `0020`), L2 (`apb`).
- **CI:** the mode runs in part 3 of the `e1` job ([`ci-e1-parts.md`](ci-e1-parts.md)).

## Evidence of record

- **CI run of record:** 49414963486 (`build-i2pd-fork`) on commit
  `9860baa504a3828edab6cbaf210ebf4622678570`, branch `l2/ci-split-appendix-b`.
- **Build job** (6 min 35 s): V1-V6 ok (series `0001-0020`, 20/20), both images
  built, unit tests passed in both, `test-i2cp-session-options: all checks passed`
  twice (`build.log` lines 373 and 1269), `result.txt` overall success.
- **`apb` directory (part 3):** `runs/9860baa…/e1/49414963486-1/apb-20261215T001716Z/`
  in the `ci-evidence` branch; rows as recorded in `apb.txt`:
  - `OK(apb): 0: no test hooks configured (no inim.test.* in srv/cli i2pd.conf)`
  - `OK(apb): C0: S0 accepted (first accept line), on both floodfills; C accepted; key ring entry set; C resolved S0`
  - `OK(apb): 1: sessions that can publish without the require option, with type 3 or with auth 2 refused (SessionStatus 4, 5 srv.log lines with their refuse reason)`
  - `OK(apb): 2: reconfigure: N kept private -> 2; N made public -> 3 (one srv.log line); S0 with require=false -> 2, its type-3 LeaseSet still refused`
  - `OK(apb): 3: type-3 LeaseSet2 and type-1 LeaseSet refused, not published`
  - `OK(apb): 4: Encrypted LeaseSet2 without the session's X25519 key, or with another one, refused`
  - `OK(apb): 5: no client auth, PSK with random keys, PSK with the session's own key: all refused`
  - `OK(apb): 6: S4's LeaseSet accepted; i2cp.leaseSetClient.dh.000 did not add C (HostReply 1, 'Client cookie DH not found'); no 'auth keys read' in srv`
  - `OK(apb): 7: S5 with i2cp.leaseSetClient.psk.000: DH LeaseSet accepted, C resolved it`
  - `OK(apb): 8: i2cp.leaseSetPrivKey refused on srv (owner side) and on cli (client side), SessionStatus 4 and the log line on each`
  - `OK(apb): 9: S7 with i2cp.leaseSetSecret: accepted under the store hash without a secret, C resolved its b33; no leaseSetSecret in the pinned sources`
  - `OK(apb): 10: no floodfill stored N, R2a, R2b, R3a, R3b, R4a, R4b or R4c; S0, S4, S5, S7 on both; C's lookups of N and R2a: HostReply 1`
  - `OK(apb): 11: a datagram from C reached S0 and S0's reply reached C`
  - `OK(apb): 12: srv.log: 13 accept lines, all for S0, S4, S5 or S7; 8 F-12 refusal lines`
  - `OK(V7): srv_store_hash == F-12 accept line in srv.log`, `DONE (apb: facts recorded; rows checked by apb-verdict.py)`.
  - The three parts were green with `e1_passed_on_retry: none` each: no mode failed,
    and no `failed-*` directory is present.

### First CI run on commit `7bc4158` (run 49365548188), not a run of record

Three attempts, each red in one or two other modes; `apb` passed all 13 rows in
every attempt, and the build job ran `test-i2cp-session-options` green in both
images.

| Attempt | Part 1 | Part 2 | Part 3 |
|---|---|---|---|
| 1 | green | ev1 criterion 4 | e3 rows 3 and 6 |
| 2 | (not re-run) | f4deny | e3 row 1 |
| 3 | (not re-run) | ev1 criterion 4 | green |

- **ev1 criterion 4.** The probe waited 60 s for the first
  `leaseset_verified`; it came 89 s and 67 s after the first publication. The
  wait is now 120 s, as for criterion 5 ([`f5-test-matrix.md`](f5-test-matrix.md)).
- **f4deny and e3.** Stand flakes: in f4deny the SYN never reached `srv`
  (no drop line), in e3 row 1 the stream acknowledged 98 of 100 messages with
  15 retransmits. Neither mode touches the code of `0020`, and no `0020` log
  line appears in any failed mode.
- **What changed.** Instead of re-running whole parts, a failed mode is now
  retried once inside its part, with the failed attempt kept as evidence
  ([`ci-e1-parts.md`](ci-e1-parts.md), "Retry inside a part"). The run of
  record is a fresh run on the commit that carries this change.

## Unit tests (patch `0020`, local, 2026-12-14)

Test-hook build of `0001–0020` (Ubuntu 24.04, gcc 13.3):

```
P1 17 option sets: publishing without the require option, type other than 5, auth other than 1 refused; private sessions allowed
P2 the check reads the options as I2CPDestination does (public, require) for all 17 option sets
P3 reconfigure: making a session public without the require option refused, exactly when i2pd's Reconfigure would make it public; sessions that require client auth unrestricted
P4 over a Unix socket: CreateSession without the require option, with auth type 2, with i2cp.leaseSetPrivKey -> SessionStatus 4
test-i2cp-session-options: all checks passed
L11 PSK with the session's own key: refused with DH required, accepted otherwise; DH accepted
test-i2cp-els: all checks passed
```

`test-i2cp-unix` passes unchanged. The regular image and both images' full
test lists are built by the build job (see Regression).

### Mutations

Each mutation applied alone to `0001–0020`, the libraries rebuilt, both tests
run; M2 also on the stand.

| ID | Mutation | `test-i2cp-session-options` | `test-i2cp-els` | Stand `apb` |
|---|---|---|---|---|
| M1 | `CreateSession` does not call the session check | **killed** (P4) | pass | — |
| M2 | `ReconfigureSession` does not call the reconfigure check | pass | pass | **killed** (row 2: N made public, `SessionStatus` 2; every other row OK) |
| M3 | an unparsable `i2cp.dontPublishLeaseSet` read as private | **killed** | pass | — |
| M4 | the `i2cp.leaseSetType` check removed | **killed** | pass | — |
| M5 | `i2cp.leaseSetAuthType` 2 allowed | **killed** | pass | — |
| M6 | the DH-scheme check in F-12 removed | pass | **killed** (L11) | — |
| M7 | the scheme always recorded as DH | pass | **killed** (L11) | — |
| M8 | the reconfigure check reads an unparsable value as private | **killed** (P3) | pass | — |

## Stand mode `apb` (local, 2026-12-14)

Four routers on loopback as in every mode (netid 77, NTCP2), test-hook images;
srv and cli with I2CP on Unix sockets and the control channel. About 5 minutes
a run.

| Row | `0001–0020` (run `apb-20261214T173352Z`) | `0001–0019` (run `apb-20261214T174013Z`) |
|---|---|---|
| 0 | OK | OK |
| C0 | OK | OK |
| 1 sessions refused at creation | OK: x1–x5 `SessionStatus` 4, five `session refused` lines; N created | **FAIL**: x1–x5 created (`SessionStatus` 1) |
| 2 reconfigure | OK: N kept private 2, made public 3 (one `reconfigure refused` line); S0 require=false 2, its type-3 LeaseSet refused | **FAIL**: N made public 2 |
| 3 type 3, type 1 | OK | OK |
| 4 X25519 key | OK | OK |
| 5 no auth, PSK, PSK with the session's key | OK: R4c `per-client auth is PSK, not DH` | **FAIL**: R4c accepted |
| 6 `dh.nnn` | OK: C `HostReply` 1, `Client cookie DH not found` | OK |
| 7 `psk.nnn` | OK | OK |
| 8 `leaseSetPrivKey` | OK: srv and cli `SessionStatus` 4 | OK |
| 9 `leaseSetSecret` | OK | OK |
| 10 not published | OK: no store for N, R2a, R2b, R3a, R3b, R4a, R4b, R4c | **FAIL**: N's type-3 LeaseSet stored 5 times, R4c's 2 times |
| 11 datagrams | OK | OK |
| 12 srv.log accounting | OK: 17 accept lines, all S0/S4/S5/S7; 8 refusal lines | **FAIL**: an accept line for R4c; 7 refusal lines |
| V7, secret scan | OK | OK |

The refusal lines on `0001–0020`, one per session:

| Session | srv.log |
|---|---|
| x1, x2, x3 (none; require=false; require=yes) | `I2CP: B-01/B-03: session refused: inim.requireClientAuthLeaseSet is not true and the session can publish its LeaseSet (i2cp.dontPublishLeaseSet is not true)` |
| x4 (type 3) | `… session refused: i2cp.leaseSetType is not 5` |
| x5 (auth 2) | `… session refused: i2cp.leaseSetAuthType is not 1 (DH)` |
| N made public | `I2CP: B-01/B-03: reconfigure refused: the session would publish its LeaseSet (i2cp.dontPublishLeaseSet is not true) and does not require client auth (inim.requireClientAuthLeaseSet)` |
| R2a, S0 unasked | `I2CP: F-12: LeaseSet2 of type 3 refused, not published: …` |
| R2b | `I2CP: F-12: LeaseSet (type 1) refused, not published: …` |
| R3a | `… Encrypted LeaseSet2 refused, not published: outer signature, blinded key or inner layer invalid (no ECIES-X25519 LeaseSet key in this session)` |
| R3b, R4b | `… (the session's ECIES-X25519 key must be one client-auth entry)` |
| R4a | `… no per-client auth (this session requires DH client auth)` |
| R4c | `… per-client auth is PSK, not DH (this session requires DH client auth)` |
| P6a (srv), P6b (cli) | `I2CP: i2cp.leaseSetPrivKey is rejected in the INIM fork, session refused` |

## What the runs show

- **The first gap was real, and worse than a refused session.** On
  `0001–0019` a private session (`i2cp.dontPublishLeaseSet=true`, no require
  option) could be reconfigured to public, and the router then published its
  ordinary type-3 LeaseSet: both floodfills logged
  `Store request: LeaseSet2 of type 3` for it. With `0020` the reconfigure gets
  `SessionStatus` 3 and nothing is stored.
- **The second gap was real.** A PSK-authorized LeaseSet whose key is the
  session's own X25519 private key was accepted and published on `0001–0019`;
  with `0020` it is refused. PSK with other keys was refused before as well
  (it does not decrypt).
- **The other rows needed no change.** Type 3 and type 1 LeaseSets,
  Encrypted LS2 without the session's X25519 key or without client auth were
  refused by F-12; `i2cp.leaseSetClient.dh.nnn`, `…psk.nnn` and
  `i2cp.leaseSetSecret` have no effect on an I2CP session;
  `i2cp.leaseSetPrivKey` is refused on both sides (patch `0002`).

In the M2 run N was made public but published nothing before the mode ended
(on `0001–0019` it was stored five times): row 10 depends on when the router
republishes, row 2 does not.

## Checks of the verdict

`apb-verdict.py` on the `0001–0020` run's facts and logs, one fact changed at
a time; the matching row, and only that row, failed:

| Changed | Row |
|---|---|
| x3 got `SessionStatus` 1 | 1 |
| N not created | 1 |
| N's reconfigure to public accepted | 2 |
| R2b's fact line missing | 3 |
| R3b refused for another reason | 4 |
| R4c refused for another reason | 5 |
| C resolved S4 | 6 |
| S5 not on both floodfills | 7 |
| P6b created | 8 |
| C could not resolve S7 | 9 |
| C's lookup of N answered | 10 |
| S0's reply lost | 11 |
| R3a's store hash = S0's (recounted from the floodfill logs) | 10 |
| nothing changed | none |

A missing `apb_dest` line, floodfill log or source directory, or an
`inim.test.*` line in a router config, fails too (the whole mode, row 9 or
row 0).

## Regression (local, 2026-12-14)

- **Build job** (`build-i2pd-fork.yml` steps run locally on a fresh copy of the
  branch): series `0001–0020` applied (V1, V4: 20/20), both images built, all
  unit tests passed in both, `test-i2cp-session-options` twice; V1–V6 ok.
- **CI run 49414963486:** all 30 modes green in three parts (part 1 49 min,
  part 2 62 min, part 3 75 min).
- **`e1` part 3** (the job's steps with `E1_PART=3`; the parts file cut to
  `apb e10 case1` for time): selftest ALL PASS (162), the three modes PASS,
  V1–V8 ok, the record written as `result-part3.txt` in
  `runs/<sha>/e1/<run>-1/`. The same evidence checked as part 2 failed V8
  (`els1: expected exactly 1 run dir`), recorded as `result-part2.txt`
  (`overall: invalid`) next to part 3's: the parts do not overwrite each other.
- **Stand modes** on `0001–0020`: `apb`, `e10`, `case1` (above), `els1`,
  `ctl2`, `f4allow`: PASS. Every owner session of the stand sets
  `inim.requireClientAuthLeaseSet=true`; the probe's client sessions set
  `i2cp.dontPublishLeaseSet=true`, so patch `0020` refuses none of them.

## Not covered

See the design, §5.

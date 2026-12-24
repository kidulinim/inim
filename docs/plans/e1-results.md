# E-1 results — Secret LeaseSet with DH authorization

**Verdict: PASSED** (all seven Appendix C cases, ten test modes).
Specification: v0.11, Appendix C E-1. Criteria: [`e1-test-matrix.md`](e1-test-matrix.md).

| Field | Value |
|---|---|
| i2pd base | 2.61.0, commit `635b013a612ff47278ef02acf8580a28e10e26c5` (pinned, [UPSTREAM.md](../../i2pd-fork/UPSTREAM.md)) |
| Fork patches | `i2pd-fork/patches/0001–0003` (F-1, F-11, test-only hooks) |
| Build | `-DINIM_TEST_HOOKS` (test-only hooks compiled in; regular build has no hook symbols, checked with `nm`) |
| Topology | Loopback test network (netid 77): 2 floodfills, server router `srv`, client router `cli`; four separate i2pd processes, each with its own data dir and keys; `cli` resolves `srv` only through the floodfills |
| Server | stock i2pd server tunnel: `i2cp.leaseSetType=5`, `i2cp.leaseSetAuthType=1`, one `i2cp.leaseSetClient.dh` entry (case 7: no client auth) |
| Client | I2CP session of a Python probe (`e1-probe.py`) on `cli`; key ring filled by the test-only preload file |
| Runner | `i2pd-fork/scripts/ci-e1-cases.sh` → `e1-run.sh <mode>`; rule self-test `e1-selftest.sh` (100 checks) runs first |
| Evidence | CI job `e1`; raw logs in the `ci-evidence` branch, `runs/<commit>/e1/<run-id>/<case>-<time>/` |

## Evidence of record

| Run | Code | Result |
|---|---|---|
| CI `e1` run [47624809544](https://github.com/kidulinim/inim/actions/runs/47624809544) (2026-12-06), first run of this repository | `e8ada067a3a82451e5753a2e6f9de32d414d972c` (this commit) | **10/10 modes PASS**, validators V1–V8 ok, 52 min; `ci-evidence`: `runs/e8ada067a3a82451e5753a2e6f9de32d414d972c/e1/47624809544-1/` (build log in `runs/e8ada067…/build.log`) |
| CI run 47525205426 (2026-12-05), before the repository was re-created | earlier 12-patch form of the same fork code; the patched i2pd source is identical after removing comments (only one help string of the test build differs) | 10/10 modes PASS, validators V1–V8 ok, ~50 min |
| Local full suite (2026-12-05), loopback stand, `ci-e1-cases.sh` | the consolidated 3-patch series and scripts of this commit | 10/10 modes PASS, 51 min; case 6: expiry 9 min after send1, send2/send3 → 21, 0 deliveries in 300 s, 1 client DatabaseLookup in the resolve2 window, send4 delivered; case 4: `ecies_sessions=1->0` |
| Observed, first run of this repository (run 47624809544) | | case 6: temporal markers in order with window >= 300 s, derive hash matched published hash, resolve1/resolve2 each 1 client DatabaseLookup, send2/send3 → 21 (no self-heal), send4 delivered; case 7: type-5=2/2, rejection with `no per-client auth` suffix (V8 markers for case6/case7 verified) |

## Results per case

| Case | Mode(s) | Expected | Observed (CI 47525205426) |
|---|---|---|---|
| 1 Right key | `case1`, `case1b` | `HostReply result=0`, identity == srv; srv receives the message | identity match (sha256 of the returned identity == srv ident); srv-side receipt within 15 s |
| 2 Wrong key | `case2` | fail closed | `LeaseSet2: Client cookie DH not found` → `New remote encrypted LeaseSet2 failed`; `HostReply result=1` |
| 3 No key | `case3` | fail closed (ADR-019) | `F-1: no key ring entry …, decrypting without a key`; `HostReply result=1` |
| 4 Key removed, established two-way session | `case4` (+ `case4nc` control) | session closed, no further delivery, re-resolve fails | session established via streaming SYN/reply; hook `result=removed, ecies_sessions=1->0`; LeaseSet cache evicted; no receipt on srv in 30 s after removal; re-resolve `result=1`. Control without removal: delivery continues |
| 5 Key removed, cached LeaseSet | `case5` (+ `case5nc` control) | cache evicted, later access fails | second resolve served from cache (no DatabaseLookup); after removal re-resolve `result=1`, `no key ring entry`. Control: still resolvable |
| 6 LeaseSet expired | `case6` | core re-resolves via HostLookup, delivery resumes | srv LeaseSet expired in the client cache 9 min after send1; send2 and send3 → status 21 (NoLeaseSet), 0 messages delivered in the 300 s after send2; resolve2 → `result=0`, identity == srv; 1 client DatabaseLookup for the re-derived store hash in the resolve2 window (srv's own publish-verification lookups excluded); send4 delivered |
| 7 LeaseSet without per-client auth | `case7` | rejected | `New remote encrypted LeaseSet2 failed: no per-client auth`; `HostReply result=1`; srv's type-5 LeaseSet on both floodfills |

Every case also passes: srv identity == `Local address` in `srv.log` (V7), the
case's marker lines (V8), no secret material in the run directory (secret
scanner over keys and key-ring values in all encodings).

## Findings worth keeping

- **Store-hash lookups are not all the client's.** srv verifies each publication
  with a DatabaseLookup of its own store hash (5–8 s after a publish, then every
  100 s). A floodfill log line does not say who asked. The case-6 check therefore
  excludes srv's lookups using srv's own log (verification outcome, late reply,
  schedule); in every run exactly two lookups are left: resolve1 and resolve2.
  Case 5 counted all lookups until 2026-12-09, when one of srv's verification
  lookups landed in its cache-hit window (CI run 48097667452, commit `636e769`,
  the F-5 commit; the second resolve itself was a cache hit). Since patch 0010
  each lookup is attributed exactly by the reply path it names; only lookups
  srv provably made are excluded ([matrix note](e1-test-matrix.md#case-5--key-removed-while-a-leaseset-is-cached)).
  Case 6 uses the same attribution since then: its schedule rule had given a
  client lookup to srv in a local run (fail closed, no CI run affected).
- **One-way traffic never creates an ECIES-X25519 session.** i2pd registers the
  outbound session only when the peer's NewSessionReply arrives; revocation
  must be tested on an established two-way session (spec v0.11 §0.8).
- **i2pd's LeaseSet key file.** A stock destination uses a random LeaseSet
  encryption key stored in `destinations/<ident b32>.<type>.dat`; case 4 seeds
  srv's key under that name and checks the file is used byte-for-byte
  (spec v0.11 §6.5, `ecies_static_pub[]`).
- **LeaseSet lifetime in the client cache** is about 9–11 min (tunnel
  expiration 660 s, cleanup sweep 44–74 s). After expiry `SendMsgTo` returns
  NoLeaseSet (21) and only a b33 HostLookup restores delivery (spec §7.10).
  **Since 2026-12-24** (fork patch `0026`) the router looks an expired
  LeaseSet of a resolved b33 up again itself, by the hash of the day; case 6
  has a second edition ([e1-test-matrix.md](e1-test-matrix.md)).

## Limitations

- Routers run on one host (loopback, separate processes and data dirs); this is
  the agreed E-1 topology. Behaviour over the public I2P network is not covered.
- The key ring is filled by a test-only preload file and keys are removed by a
  test-only trigger file (patch 0003); production uses the F-8 control channel.
- The client is a Python I2CP probe, not the Rust core; §15.1 product tests are
  separate criteria (Phases 4–5).

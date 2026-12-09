# E-4 results — server reply to a client whose LeaseSet it cannot decrypt

**Verdict: PASSED.** Every criterion passes; the CI run of record is below.

- **Criteria:** [`e4-test-matrix.md`](e4-test-matrix.md), fixed before the
  first run; criterion 6's upper bound revised once, before any CI run (see
  the matrix).
- **Lane:** L2 stand. No router change is needed.

## Answer (for §6.5 and ADR-005)

**Yes, the server can reply — for a limited time, and only by identity.**

1. Every message from C carries C's own LeaseSet: the router bundles the
   **inner, unencrypted** LeaseSet2 of C's Encrypted LeaseSet inside the
   end-to-end encrypted garlic message. S stores it under C's **identity
   hash** and replies with it (MessageStatus 4). S needs no credential for C
   and makes no netDb request for C.
2. S still cannot **resolve** C: a b33 lookup fails closed (no key ring
   entry), and nothing is published under C's identity hash. While S holds
   the copy, a b32 (identity-hash) lookup is answered from it.
3. The copy lives until **that LeaseSet's own expiry**: max(published +
   600 s, last lease end), i.e. about 10 min after C *built* it. C bundles
   its LeaseSet again only when it has changed, so the copy can expire well
   before 10 min after C's last message. The router drops it at its next
   cleanup (every 44–73 s); from then on a send by S fails with
   **MessageStatus 21 (NoLeaseSet)** and is not delivered.
4. C's next message brings a fresh copy and the reply path works again (C
   re-resolves S's b33 first when its own copy of S has expired, as in E-1).

For the core: a server may answer a client it has no credential for only
while the copy of the client's last bundled LeaseSet is valid. It must not
plan to start a message to that client later; NoLeaseSet (21) is the
expected result then. Enrollment (§6.5) does not depend on this: `ENROLL_RESP` goes
over a new connection with `kAB_priv` in Alice's key ring.

Related design point found while reading the code (not tested here): with
the F-4 allowlist on, S's router drops C's first New Session before any
payload, because C's static key is unknown to S. `ENROLL_REQ` from a not yet
known Bob therefore needs an F-4 rule while an invitation is outstanding
(ADR-005 / F-4).

| Field | Value |
|---|---|
| i2pd base | 2.61.0, commit `635b013a612ff47278ef02acf8580a28e10e26c5` (pinned) |
| Fork patches | `i2pd-fork/patches/0001–0008`, unchanged; test-hook build (the CI `e1` image), no `inim.test.*` option used |
| Stand | E-1 loopback network (netid 77): `ff1`, `ff2`, `srv`, `cli`; I2CP and the control channel on Unix sockets only |
| S / C | I2CP owner sessions (ADR-018, `build-els`), `inim.requireClientAuthLeaseSet=true`; S's LeaseSet lists the credential C holds, C's lists one no key ring holds |
| Runner | `e1-run.sh e4`; rule self-test `e1-selftest.sh`: 139 checks |
| Evidence | CI job `e1`; raw logs in the `ci-evidence` branch, `runs/<commit>/e1/<run-id>/e4-<time>/` |

## Evidence of record

`95c69c0` is the code commit as delivered in the bundle. Applied with
`git am` or rebased, its id changes; its tree is
`70da295ad44933d4a6d51c30ea47addaf8a4066b` on top of `12a8c1c`.

| Run | Code | Result |
|---|---|---|
| CI [48239812765](https://github.com/kidulinim/inim/actions/runs/48239812765) (run of record) | `a43b8ef536bf89703a814a845c966fc5bce86913` (E-4 merged in `main` via `l2/e4-reply-path`) | `success`. **23/23 modes PASS**, mode `e4` PASS (scenario expectations; log criteria checked in `e1-run.sh`), V1–V8 ok. `build` 7 min, `e1` 106 min (2026-12-09). Evidence: `runs/a43b8ef536bf89703a814a845c966fc5bce86913/e1/48239812765-1/e4-20261209T073520Z/`. |
| Local, first run (2026-12-08, 13:03–13:17 UTC) | `95c69c0` scripts before two checker fixes (below) | probe: all scenario expectations met. `e1-run.sh`: 0, C0, 1–5, 7, 8, V7 OK, secret scan clean; **6 FAIL by a checker bug** (it read the `e4_p6_wait` line instead of `e4_p6`, whose values were `expired_line=True in_window=True ls_updates_during_silence=0`). 14.5 min, 1 stand attempt |
| Local, fresh checkout of `95c69c0` (2026-12-08, 13:20–13:41 UTC) | `95c69c0`, clean tree | selftest ALL PASS (139); `case1` and `e2` PASS (regression of the shared stand files); **`e4` PASS**: all criteria OK, V7 OK, secret scan clean; 13 min 57 s, 1 stand attempt. Same picture as the first run: copy expiry computed 13:39:46, dropped 13:40:17 (+ 31 s); `e4-late` → 21; recovery OK. V7/V8 checked locally on this run dir (`PUSH=0`, synthetic `build.log` for V1–V6 only): ok; without the `OK(e4): 6:` line V8 fails |

Checker fixes in `95c69c0` (made after the first run, before the second):
the e4 criteria read probe markers by exact name (`e4_marker`, selftest
T137–T139), and criterion 6's upper bound is + 75 s instead of + 60 s
(cleanup period 44 + rand(0..29) s; the first run dropped the copy at
+ 57 s, inside both bounds). No behavior was re-interpreted.

## Level 2 — stand mode `e4`, first local run (times UTC)

| # | Result |
|---|---|
| 0 | No `inim.test.*` in `srv`'s or `cli`'s config |
| C0 | `srv.log`: 4 F-12 accept lines, all S's store hash; `cli.log`: 6, all C's; 0 refused, 0 unreadable inner layer. Both store hashes on 2/2 floodfills before step 1. `keyring.set` ok, `InimControl: keyring.set … -> ok` in `cli.log` |
| 1 | 13:06:03 S's b33 lookup of C → `result=1`; `no key ring entry for <B_C>` |
| 2 | 13:06:03 S's b32 lookup of C → `result=1`; floodfills answered "not found" within the same second |
| 3 | C resolved S (`result=0`, identity of `srv.keys`), `e4-ping` sent 13:06:05; S received it; `srv.log`: `New remote LeaseSet added`; C's MessageStatus 4 |
| 4 | `e4-pong` from S to C's identity: MessageStatus 4, delivered; no `Requesting <C>` in `srv.log` |
| 5 | S's b33 lookup of C → `result=1`, `no key ring entry`; S's b32 lookup of C → `result=0`, identity of `cli.keys`, no netDb request |
| 6 | Silence from 13:06:15. C had built one LeaseSet before it (13:06:02, 1 lease, the one bundled with `e4-ping`); its computed expiry 13:16:02. `srv.log`: `Remote LeaseSet <C> expired` at 13:16:59 (+ 57 s, one cleanup period); no LeaseSet from C during the silence. C's newer LeaseSets (13:06:17, 13:15:42, …) never reached S |
| 7 | `e4-late` at 13:16:59: MessageStatus **21**; `srv.log`: `Requesting <C>` then `<C> was not found on 7 floodfills`; not delivered within 30 s |
| 8 | 13:17:30 C re-resolved S (`result=0`) and sent `e4-ping2`; 13:17:32 `srv.log`: `New remote LeaseSet added`; `e4-pong2`: MessageStatus 4, delivered |
| V7 | `srv_store_hash` = the first F-12 accept line (S) |

No mutation run: the same run already holds the negative of each positive
check, from the same probe code — 1, 2 and 5 show what S cannot do, and 7
is the send of 4 failing once the copy is gone.

## Not shown by E-4

- The F-4 allowlist during enrollment (allowlist off here; see above).
- Streaming (E-3 decides the data plane); the LeaseSet bundling is the same.
- Product-level enrollment through the Rust core (Phase 4).

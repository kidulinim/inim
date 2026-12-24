# E-4 test matrix — server reply to a client whose LeaseSet it cannot decrypt

Criteria are fixed before the first run and not revised after it (same rule as
E-1, E-2, F-4, ADR-018 and F-8). Written on 2026-12-08 together with the code
that checks them, before the first stand run.

- **Spec:** v0.11, Appendix C E-4 ("Can a server reply to a client whose
  LeaseSet it cannot decrypt? — Documented; Enrollment works either way");
  §6.5 step 3 marks the question [TV]. One criterion in the register:
  AC-P1-E04.
- **Results:** [`e4-results.md`](e4-results.md).
- **Lane:** L2 stand. No router change: patches `0001`–`0008` as in `main`.

## Question and expected answer (from the code, to be confirmed by the run)

In §6.5 terms: Bob (the client, **C**) holds a credential for Alice's
Destination (the server, **S**); Alice holds none for Bob's. Both
Destinations are Secret (Encrypted LeaseSet2, per-client DH auth).

Reading of the pinned i2pd 2.61.0 + fork:

1. A sender bundles **its own LeaseSet** in the garlic message to the peer:
   `LeaseSetDestination::GetLeaseSet()` returns the **inner, unencrypted**
   LeaseSet2 of an Encrypted LeaseSet ("always non-encrypted"). For an I2CP
   owner session (ADR-018) the router has that inner layer because F-12
   decrypts it with the self entry (`LocalEncryptedLeaseSet2` keeps
   `m_InnerLeaseSet`).
2. The receiving Destination stores that LeaseSet2 in its remote-LeaseSet
   cache **under the sender's identity hash** (`HandleDatabaseStoreMessage`,
   type 3: "New remote LeaseSet added"), after checking that it lists the
   session's static key.
3. A reply by identity (`I2CPDestination::SendMsgTo`) finds that copy and is
   sent. So **S can reply**, without any credential for C.
4. The copy is not under C's blinded store hash, so a b33 lookup by S still
   goes to the netDb and fails closed (no key ring entry). Nothing is
   published under C's identity hash, so a b32 lookup succeeds only while the
   copy is cached.
5. The copy lives until the inner LeaseSet's own expiry
   (`published + expires`; the stand-in core sets `expires` =
   max(600 s, last lease end − published)); the cleanup timer then drops it
   ("Remote LeaseSet <ident> expired"). That timer runs every 44 s + a random
   0–29 s (`DESTINATION_CLEANUP_TIMEOUT`, `_VARIANCE`). After that, a send by S does a b32
   lookup, which fails: I2CP `MessageStatus` 21 (`NoLeaseSet`).
6. New traffic from C (after C re-resolves S's b33, as the core does when its
   copy has expired — E-1) brings a fresh copy and the reply path works again.

## Stand

| | srv | cli |
|---|---|---|
| Destination | **S** = `srv.keys`, I2CP owner session (ADR-018) | **C** = `cli.keys`, I2CP owner session (ADR-018) |
| Encrypted LeaseSet lists | `SRV_AUTH_PUB` (the credential C holds) + self | `CLI_A_PUB` + self; **no key ring in the stand holds `CLI_A_PRIV`** |
| Key ring | never set | one entry over `cli`'s control channel (F-8): S's blinded identity → `SRV_AUTH_PRIV` |
| Options | `inim.requireClientAuthLeaseSet=true` | same |
| F-4 allowlist | off (see "Out of scope") | off |

I2CP and the control channel on Unix sockets only (as in `ctl*`). No
`inim.test.*` option. Every message is a raw datagram (protocol 18) with its
own I2CP nonce, so the router's final `MessageStatus` (4 = sent with a
LeaseSet, 21 = no LeaseSet) is matched to it.

## Criteria — stand mode `e4`

A **slice** is the part of a router log written from just before the action
until the expected line appears (≤ 15 s after the answer), or 2 s after the
answer when no line is expected.

| # | Criterion |
|---|---|
| 0 | No `inim.test.*` option in `srv`'s or `cli`'s config. |
| C0 | Every F-12 accept line in `srv.log` has S's store hash for its UTC day, and every one in `cli.log` has C's; no F-12 refusal, no unreadable inner layer, on either router. Both store hashes are on every floodfill before step 1. The key ring entry for S is set over the control channel (`ok`; `InimControl: keyring.set for <C>.b32.i2p -> ok` in `cli.log`). |
| 1 | S resolves C's **b33** → `result=1`; slice of `srv.log` has `no key ring entry for <B_C>`. |
| 2 | S resolves C's **b32** (identity hash) → `result=1`; slice of `srv.log` has `Lookup by an identity hash refused` and no `Requesting <C>` (revised, see below). |
| 3 | C resolves S's b33 → `result=0`, identity = `srv.keys`. C sends `e4-ping`; S receives it within 30 s; `srv.log` after the send has `New remote LeaseSet added`. |
| 4 | S sends `e4-pong` to C's identity → final `MessageStatus` 4 and C receives it within 30 s; S made no netDb request for C's identity hash meanwhile (no `Requesting <C>` in the slice). |
| 5 | After the exchange: S's b33 lookup of C → `result=1` with `no key ring entry for <B_C>`; S's b32 lookup of C → `result=0`, identity = `cli.keys` (served from the copy, no `Requesting <C>` in the slice). |
| 6 | Silence (no message either way) from 10 s after C got `e4-pong`. In `srv.log`, from silence start until S drops the copy: no `New remote LeaseSet added` and no `Remote LeaseSet updated`. S drops the copy (`Remote LeaseSet <C> expired`, or `Destination: Remote LeaseSet expired`) **not before** the expiry of the LeaseSet C held when it sent `e4-ping` (−2 s) and **not after** the latest expiry of C's LeaseSets built before silence start + 75 s (one cleanup period, 44 + 29 s, + 2 s; revised from + 60 s, see below). |
| 7 | Then S sends `e4-late` to C's identity → final `MessageStatus` 21 (`NoLeaseSet`) within 30 s; slice of `srv.log` has `Lookup by an identity hash refused` and no `Requesting <C>` (revised, see below); C does not receive `e4-late` within 30 s after that status. |
| 8 | Recovery by client traffic: C re-resolves S's b33 → `result=0`; C's `e4-ping2` reaches S, `srv.log` has `New remote LeaseSet added` after it; S's `e4-pong2` → final `MessageStatus` 4 and C receives it within 30 s. |

A timeout (no HostReply, no final `MessageStatus`) is a FAIL, never a pass.

**Rows 2 and 7 revised on 2026-12-24**, before the first CI run with fork patch
`0026` ([f13-netdb.md](f13-netdb.md) §4). Until then S's router asked the
network database for C's identity hash and found nothing (`<C> not found`).
Now an INIM session asks for no identity hash at all; the answer to S is the
same, and the floodfills no longer learn whom S looks for. The refusal line is
written at most once a minute; the two rows lie about ten minutes apart.

**Revision of criterion 6 (2026-12-08, after the first local run, before any
CI run).** The upper bound was written as "+ 60 s" on the belief that the
remote-LeaseSet cleanup runs every 44 s. The code adds a random 0–29 s to
every period (`Destination.cpp`, `DESTINATION_CLEANUP_TIMEOUT_VARIANCE`), so a
correct router can drop the copy up to 73 s after its expiry. The first local
run passed the old bound at + 57 s; the bound is now + 75 s. Only the bound
changed, from the code, not from a failing result. The lower bound, and
everything else, is unchanged.

## Run-level

- V7: `e4` binds `srv.log` like the ADR-018 modes: `srv_store_hash` (from
  `srv.keys` and the day of the first F-12 accept line) = the store hash of
  the first F-12 accept line of the same run's `srv.log` (S is the only owner
  on srv).
- V8: one `e4-<time>/` run dir, `e4.txt` with the `OK(e4): 0:`, `C0:`, `1:`
  … `8:` and `OK(V7)` markers, `PASS (scenario expectations`, no FAIL line,
  no key material.
- Secret scan: as for every mode, plus both owner LeaseSet keys.
- Duration: about 17 min (step 6 waits for the copy to expire, ≈ 10 min).
  An owner LeaseSet built within 10 min before UTC midnight is refused by
  F-12 (it would expire after its blinding day), so `e4` does not start
  between 23:20 and 00:00:30 UTC (own guard, in addition to the shared one).
- CI: one run of record with all modes, 21 = 20 existing + `e4`. The `e1`
  job then takes about 105 min; its timeout goes from 120 to 150 min.

## Out of scope

- The F-4 allowlist during enrollment. With the allowlist on, S's router
  drops C's first New Session before any payload, because C's static key is
  not yet known to S (f4deny / elsdeny show that drop). Enrollment step 3
  (`ENROLL_REQ` from an unknown Bob) therefore needs a rule for F-4 while an
  invitation is outstanding. That is a design question for ADR-005 / F-4,
  not a stand result; E-4 runs with the allowlist off.
- Streaming (E-3 decides the data plane); the reply mechanism is the same
  garlic LeaseSet bundling.
- Product-level enrollment through the Rust core (Phase 4).

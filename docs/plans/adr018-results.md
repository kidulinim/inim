# ADR-018 results — Encrypted LeaseSet built by the core over I2CP

**Verdict: PASSED.** Every criterion passes; the CI run of record is below.

- **Decision:** [ADR-018](../adr/ADR-018-encrypted-leaseset-construction.md), Option A.
- **Criteria:** [`adr018-test-matrix.md`](adr018-test-matrix.md), fixed before the first run.

| Field | Value |
|---|---|
| i2pd base | 2.61.0, commit `635b013a612ff47278ef02acf8580a28e10e26c5` (pinned) |
| Fork patches | `i2pd-fork/patches/0001–0007`; ADR-018 = `0006` (F-4 options for I2CP sessions), `0007` (F-12) |
| Unit tests | `tests/test-i2cp-els` (L1–L10, I1–I5), `tests/test-allowlist` check 5; both builds |
| Stand | E-1 loopback network (netid 77). `srv` runs I2CP on port 7655 and no server tunnel. The owner of `srv.keys` is an I2CP session on `srv`; its LeaseSet comes from `e1-keyhelper build-els`. The client is the probe's session on `cli`. |
| Runner | `ci-e1-cases.sh`, 17 modes: 10 E-1, 3 F-4, 4 ADR-018. Rule self-test `e1-selftest.sh`: 119 checks. |
| Evidence | CI job `e1`; raw logs in the `ci-evidence` branch, `runs/<commit>/e1/<run-id>/<mode>-<time>/` |

## Evidence of record

| Run | Code | Result |
|---|---|---|
| CI [47778299808](https://github.com/kidulinim/inim/actions/runs/47778299808) (run of record) | `6789e52891d6cf27757177ec350d907ee7a89cde` | `success`. **17/17 modes PASS**, V1–V8 ok. `build` 5 min, `e1` 74 min (2026-12-07 08:12–09:33 UTC). Evidence: `runs/6789e52891d6cf27757177ec350d907ee7a89cde/e1/47778299808-1/`. |
| CI [47712375941](https://github.com/kidulinim/inim/actions/runs/47712375941) (attempt, not of record) | `bf7a0cbd` | `invalid`. 15/17 modes PASS; `els1` and `elsdeny` FAIL for test-side reasons (UTC midnight; same-second `published` from the stand-in core), V8 FAIL. See the matrix's procedure addendum and ADR-018 fact 8. Evidence: `runs/bf7a0cbd6cfc1554d63c6007a05dcf9886592c06/e1/47712375941-1/`. |
| Local, emulated workflow (2026-12-06/07) | the ADR-018 commit | See below |

How the local run was done:

- the `build` and `e1` job steps were run verbatim from `build-i2pd-fork.yml`;
- `ci-evidence.sh` then ran with `PUSH=0`.

What it showed:

- **17/17 modes PASS**: 10 E-1, 3 F-4, 4 ADR-018. The suite took 74 min.
- V1–V8 ok: V1/V4 7/7, V2 four markers, `evidence validation PASS`.
- Unit tests pass in both builds.
- Selftest: `ALL PASS (115)` (119 after the procedure addendum).

## Level 1 — unit tests

`test-i2cp-els: all checks passed` and `test-allowlist: all checks passed` in
the regular and the test-hook build.

| # | Result |
|---|---|
| L1 | Stock I2CP ingestion of a DH-auth LeaseSet: no inner layer, store hash zero (the defect) |
| L2 | F-12 with the self entry: accepted; store hash = `BlindedPublicKey(identity).GetStoreHash(day)`; inner LS2 byte-equal to the built one |
| L3 | The authorised client and the self key read it; a stranger does not |
| L4–L6, L8, L10 | Refused: no self entry, another session key, another Destination, a flipped byte, inner without the session key |
| L7 | No client auth: refused with DH required, accepted without |
| L9 | Expiry after the next UTC midnight (re-signed outer): refused |
| I1–I5 | `I2CPDestination` with `inim.requireClientAuthLeaseSet=true`: type 3 refused; Encrypted LS2 accepted; the same version refused (not newer); a newer one without the self entry refused; a newer valid one accepted. Checked through the published value and the installed-LeaseSet counter. |
| allowlist 5 | A `LeaseSetDestination` that is not a `ClientDestination` gets the allowlist from its options |

Mutation check before acceptance. Each mutant makes a test fail:

| Mutant | Change | Caught by |
|---|---|---|
| M1 | No key for the inner layer | L2 |
| M2 | No expiry-within-day check | L9 |
| M3 | No "inner lists the session key" check | L10 |
| M4 | No not-newer check | I3 |
| M5 | No `requireClientAuth` in ingestion | L7 |
| M6 | No type refusal in `LeaseSet2Created` | I1 |
| M7 | No `ReadAllowlist` in the base constructor | `test-allowlist` |

A first M4/M6 round survived: the published value alone cannot show a
refused equal or type-3 LeaseSet. The counter `GetNumLeaseSetsInstalled` was
added to the I2CP checks before acceptance, and both mutants are now caught.

## Level 2 — stand modes

These values come from the local emulated run. In every mode:

- C1: each F-12 accept line carries `srv.keys`' store hash of its day; no
  refusal, no unreadable inner layer;
- C2: the I2CP session logged `F-4 inbound allowlist enabled, 1 key(s)`;
- C3: the type-5 LeaseSet reached both floodfills (2/2);
- V7: the store hash binds the run directory to `srv.keys`.

| Mode | Criterion | Observed |
|---|---|---|
| `els1` | C1 | 2 accept lines (initial and one tunnel refresh), store hash `62pypbkf…` |
| | 1 resolve | `result=0`, identity = `srv.keys` |
| | 2 ping → owner | sent 04:18:54, received by the I2CP owner 04:18:54 |
| | 3 pong → client | sent 04:18:56, received by the client 04:18:56 |
| | 4 no drop | `lines=0` |
| `els2` | 1 resolve | `HostReply result=1` |
| | 2 reason | `cli.log`: `LeaseSet2: Client cookie DH not found` after the resolve: the LeaseSet was fetched under the right store hash and excluded this client |
| `elsdeny` | 1 resolve | `result=0` |
| | 2 ping | owner received nothing in 30 s |
| | 3 F-4 drop on the I2CP session | `lines=1 not_allowlisted=1` |
| | 4 noise | 0 per-packet failure lines |
| `elsrevoke` | 1 session A | resolved; ping received at once |
| | 2 republish | unsolicited CreateLeaseSet2 at 04:28:00, accepted once, published 1796592480 > 1796592466 |
| | 3 confirmation | `Publishing LeaseSet confirmed` at 04:28:21 (21 s; `PUBLISH_MIN_INTERVAL` = 20 s) |
| | 4 fresh session B | `HostReply result=1` at 04:28:32, reason line in `cli.log` |

Earlier single-mode runs (2026-12-07, before the I2CP counter was added) gave the
same results.

The first `elsrevoke` run failed for a test reason. The probe opened session B
while session A was still alive, and i2pd refuses a second session for the
same Destination (`Create session duplicate address`). The probe now ends A
first. The criteria are unchanged.

## Regression

All ten E-1 modes and all three F-4 modes pass on the same build in the same
run.

## What the CI logs show (run 47778299808)

Values from the run of record (`runs/6789e52891d6cf27757177ec350d907ee7a89cde/e1/47778299808-1/`), mode's own `<mode>.txt`:

- **`els1`** — 1 F-12 accept line, store hash `iacm6qy6fgvhkllkcsxqzbwc6yaelnppmg75au72sl2p7ois6yyq` (published 1796635399); issue ping 09:23:26 (owner received 09:23:26), pong 09:23:28 (client received 09:23:28); `refused 0 noinner 0`; type-5 2/2.
- **`els2`** — 2 accepted lines (1796635569, 1796635589), same store hash `nxcj3avdht575mjhr5nnfhbdkvsngvbkios6yly3uhb2h52su4pq`; `resolve1_time_local=09:26:30 result=1` (agent excluded from the list); reason in `cli.log`: `error - LeaseSet2: Client cookie DH not found` at 09:26:30.

- **`elsdeny`** — 4 accepted lines (1796635748, 5758, 5759, 5774), store hash `z6hke224bii6apwbpo3jjr5o4tdgexlzawp2lchggijws3xmopwq`, each strictly newer per the stand-in core rule; `refused 0 noinner 0`; `drop_report[ping..]: lines=1 not_allowlisted=1 anonymous=0 elgamal=0 auth_failed=0`; owner received nothing in 30 s; C1 4/4 ok.
- **`elsrevoke`** — 4 accepted lines, store hash `dwawc7tvbllonwcwxkyuxb2w3wo2rvenzosrorjx5bzgicqnz5ia`; unsolicited republish `published=1796635960` at 09:32:40 (`T2 1796635960 > T1 1796635946`), publish confirmed at 09:32:51 (`republish_confirmed=True`, `confirm_time_local=09:32:51`); fresh session B of the off-key client resolved `result=1` at 09:32:57; reason in `cli.log`: `error - LeaseSet2: Client cookie DH not found` at 09:32:57.

**Verdict: PASSED.** 17/17 modes PASS in the run of record (10 E-1 + 3 F-4 + 4 ADR-018), all validators V1-V8 ok, both jobs green.

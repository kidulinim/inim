# Appendix B test matrix — rows B-01 … B-07, patch 0020, stand mode `apb`

Criteria are fixed before the first CI run and not revised after it without an
owner decision (same rule as E-1…E-10, F-9). Written on 2026-12-14 together
with the code that checks them.

- **Spec:** v0.12 Appendix B ("Each row requires: observed behavior on the
  pinned fork, a two-router test, and log evidence that does not expose
  secrets"); ADR-018 C-4. Register: AC-P1-B01 … AC-P1-B07.
- **Design:** [`appendix-b.md`](appendix-b.md). **Results:**
  [`appendix-b-results.md`](appendix-b-results.md).
- **Lanes:** L1 fork patch `0020`; L2 stand mode `apb`.

## Unit rows (patch `0020`)

`test-i2cp-session-options` (new) and `test-i2cp-els` (row L11), built and run
in both images by the build job; V2 requires
`test-i2cp-session-options: all checks passed`.

| Row | Criterion |
|---|---|
| P1 | `I2CPSessionOptionsError`: refused — no options; `inim.requireClientAuthLeaseSet` false, `0`, `yes` or absent while the session can publish; `i2cp.dontPublishLeaseSet=false` or unparsable without the require option; `i2cp.leaseSetType` 3 or unparsable; `i2cp.leaseSetAuthType` 0, 2 or unparsable. Allowed — require `true` or `1`; require with type 5 and auth 1; `i2cp.dontPublishLeaseSet=true` (or `1`) with any other options. |
| P2 | The policy reads the options as the router does: for every option set of P1, an `I2CPDestination` built from it reports `IsPublic ()` and `IsClientAuthLeaseSetRequired ()` equal to the policy's reading. |
| P3 | `I2CPReconfigureOptionsError`: for a session that does not require client auth and is private, `i2cp.dontPublishLeaseSet` false or unparsable is refused, and i2pd's `Reconfigure` with the same options would indeed make the destination public; `true` or absent is allowed and leaves it private. For a session that requires client auth every reconfigure is allowed. |
| P4 | Over a Unix socket (`I2CPServer`): a signed `CreateSession` without the require option gets `SessionStatus` 4; one with `i2cp.leaseSetPrivKey` gets 4 (patch `0002`, unchanged). |
| L11 | F-12 with `inim.requireClientAuthLeaseSet=true`: a PSK-authorized LeaseSet whose key is the session's X25519 private key is refused (`PSK, not DH`); the same LeaseSet is accepted without the option (stock-compatible); a DH one is accepted. |

## Stand rows (`e1-run.sh apb`)

Every row prints `OK(apb): <row>:` or `FAIL(apb): <row>:`. A FAIL row fails
the mode.

| Row | Criterion |
|---|---|
| 0 | No test hooks configured (no `inim.test.*` in srv's or cli's `i2pd.conf`) |
| C0 | S0's Encrypted LS2 accepted, its first F-12 accept line the first in srv.log, its store hash on both floodfills; C accepted; C's key ring entries for S0, S4, S5, S7 set; C resolved S0's b33 to S0's identity |
| 1 | B-01/B-03, session (patch `0020`): the five X sessions (no options; require=false; require=yes; require + `i2cp.leaseSetType=3`; require + `i2cp.leaseSetAuthType=2`) each get `SessionStatus` 4, and srv.log has exactly five `I2CP: B-01/B-03: session refused:` lines, each with its reason; N (`i2cp.dontPublishLeaseSet=true`, no require) gets `SessionStatus` 1 |
| 2 | Reconfigure (patch `0020`): N with `i2cp.dontPublishLeaseSet=true;inbound.quantity=2` gets 2 (updated); N with `i2cp.dontPublishLeaseSet=false` gets 3 and srv.log has one `I2CP: B-01/B-03: reconfigure refused:` line; S0 with `inim.requireClientAuthLeaseSet=false` gets 2, and the type-3 LS2 S0 then hands over unasked is refused (`LeaseSet2 of type 3 refused`) |
| 3 | B-01, LeaseSet: R2a's type-3 LS2 refused (`LeaseSet2 of type 3 refused, not published`); R2b's type-1 LeaseSet refused (`LeaseSet (type 1) refused, not published`) |
| 4 | B-02: R3a's Encrypted LS2 refused with `no ECIES-X25519 LeaseSet key in this session`; R3b's refused with `the session's ECIES-X25519 key must be one client-auth entry` |
| 5 | B-03, LeaseSet: R4a refused with `no per-client auth`; R4b (PSK, random keys) refused with `the session's ECIES-X25519 key must be one client-auth entry`; R4c (PSK, the session's own key) refused with `per-client auth is PSK, not DH` (patch `0020`) |
| 6 | B-04: S4's LeaseSet accepted; C's resolve of S4's b33 gets `HostReply` 1, and cli.log has `Client cookie DH not found` at or after it; srv.log has no `auth keys read` line |
| 7 | B-05: S5's LeaseSet accepted; C resolves S5's b33 to S5's identity |
| 8 | B-06: P6a gets `SessionStatus` 4 and srv.log has `i2cp.leaseSetPrivKey is rejected in the INIM fork, session refused`; P6b on cli the same in cli.log |
| 9 | B-07: S7 created; its accept line's store hash equals `e1-keyhelper storehash` of S7's keys (no secret); C resolves S7's b33 to S7's identity; the pinned i2pd sources (`libi2pd`, `libi2pd_client`, `daemon`) contain no `leaseSetSecret` |
| 10 | Not published: at least 20 s after the last refusal, both floodfills have a `Store request` for S0, S4, S5 and S7 and none on either floodfill for N, R2a (type 3, identity), R2b (type 1, identity), R3a, R3b, R4a, R4b, R4c (type 5, store hash of the day); C's resolves of N's and R2a's b32 get `HostReply` 1 |
| 11 | ECIES-X25519 on both ends (B-02): right after C0, a datagram from C reaches S0, and S0's reply reaches C (one retry each) |
| 12 | srv.log accounts for every session: each F-12 accept line's store hash is S0's, S4's, S5's or S7's; there are exactly 8 F-12 refusal lines (R2a, R2b, R3a, R3b, R4a, R4b, R4c, S0's type 3) |

V7 (srv's store hash: S0's accept line) and the secret scan run as for every
mode; V8 requires `OK(V7)`, `OK(apb): 0:`, `OK(apb): C0:`, `OK(apb): 1:` …
`OK(apb): 12:` and `DONE (apb: facts recorded`. The rows are decided by
`i2pd-fork/scripts/apb-verdict.py` from the probe's facts and the routers'
logs; a missing fact is a FAIL.

## Before `0020`

On the `0001–0019` binary rows 1, 2 and 5 FAIL (the gaps), and with them rows
10 and 12 (what the gaps let through is published); every other row passes
(design §4). Recorded in the results, not part of CI.

## Mutations (patch `0020`)

Each must make a unit row or a stand row fail.

| ID | Mutation | Killed by |
|---|---|---|
| M1 | `CreateSession` does not call the session check | P4; stand 1 |
| M2 | `ReconfigureSession` does not call the reconfigure check | stand 2 |
| M3 | an unparsable `i2cp.dontPublishLeaseSet` read as private | P1, P2 |
| M4 | the `i2cp.leaseSetType` check removed | P1; stand 1 |
| M5 | `i2cp.leaseSetAuthType` 2 allowed | P1; stand 1 |
| M6 | the DH-scheme check in F-12 removed | L11; stand 5 |
| M7 | the scheme always recorded as DH | L11; stand 5 |
| M8 | the reconfigure check reads an unparsable value as private | P3 |

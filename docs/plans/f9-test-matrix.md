# F-9 test matrix — Datagram2 and Datagram3 over I2CP

Design: [`f9-datagrams.md`](f9-datagrams.md). Criteria are fixed before the
first stand run and not revised after it. The unit test (P1–S3) and the
mutations (M1–M11) were written together with the code and ran before the
stand mode existed.

## Level 1 — unit test `tests/test-datagram-sender`

Runs in the regular and the `-DINIM_TEST_HOOKS` build. No tunnels, no
network. Datagrams are built as an I2CP client builds them (gzip, ports in
MTIME, protocol in OS); remote LeaseSets are standard LS2 signed by their
Destinations; the delivering session is an `ECIESX25519AEADRatchetSession`
with the sender's static key.

| # | Check |
|---|---|
| P1 | Protocols 6, 17, 18 are not checked, whatever they carry |
| D3-1 | Alice's Datagram3 on Alice's session → `bound` |
| D3-2 | `fromhash` Alice on Bob's session (both LeaseSets cached) → `key_mismatch` |
| D3-3 | No ratchet session → `no_session` |
| D3-4 | No LeaseSet of the claimed sender → `no_leaseset` |
| D3-5 | `fromhash` = a store hash under which the cache holds Alice's LeaseSet (F-1) → `no_leaseset` |
| D3-6 | With options → `bound` |
| D3-7 | Options past the end; version 2 on protocol 20; 33 bytes → `malformed` |
| D3-8 | Expired LeaseSet → `no_leaseset` |
| D3-9 | LeaseSet with only an ElGamal key → `key_mismatch` |
| D2-1 | Alice on Alice's session, signature corrupted → `bound` (as `DatagramDestination`: the binding replaces the signature) |
| D2-2 | Valid signature, Bob's session, Alice's LeaseSet cached → `key_mismatch` (final) |
| D2-3 | No LeaseSet (with Bob's session, and with no session): signature over the local hash → `signed` |
| D2-4 | Signature over the sender's own hash (2.61.0 `DatagramDestination`) → `bad_signature` |
| D2-5 | Signed for another target → `bad_signature` |
| D2-6 | Payload byte flipped → `bad_signature` |
| D2-7 | With options → `signed` |
| D2-8 | Offline signature: valid → `signed` (with and without options); expired → `bad_signature` |
| D2-9 | Version 3 on protocol 19; cut inside the Destination → `malformed` |
| G1 | A valid gzip member with FLG.FNAME → `malformed` |
| G2 | One byte after the member → `malformed` |
| G3 | A second gzip member → `malformed` |
| G4 | Wrong CRC32 → `malformed` |
| G5 | Deflate-compressed Datagram3 / Datagram2 → `bound` / `signed` |
| G6 | Inflates to 64 KiB + 1 → `malformed`; exactly 64 KiB → `bound` |
| G7 | Bad magic on protocol 20 → `malformed`; 9 bytes → not checked |
| I1 | `I2CPDestination` without the option: the spoofed Datagram3 reaches the client, no counter moves |
| I2 | With the option: Alice's Datagram3 on Alice's session reaches the client, `bound` = 1 |
| I3 | `fromhash` Alice on Bob's session: not passed on, `key_mismatch` = 1 |
| I4 | No ratchet session: not passed on, `no_session` = 1 |
| I5 | Raw (18) passes, not counted |
| I6 | Carol's Datagram2 for us (no LeaseSet) passes (`signed`); one signed for Bob does not (`bad_signature`) |
| I7 | A 3-byte Data message is ignored; a length field beyond the buffer is clipped (upstream) |
| I8 | `fromhash` = Alice's store hash in the real cache (`InsertRemoteLeaseSetForTest`): not passed on, `no_leaseset` |
| I9 | `FindCachedLeaseSet`: cached and absent identities; nothing posted to the destination's io_context |
| I10 | A sender whose LeaseSet expires within 5 s: `bound`, and no lookup posted; positive control: `FindLeaseSet` of the same identity posts one |
| S1 | `SendMsgTo` with 62 686 bytes: goes on (the request for the missing LeaseSet is posted) |
| S2 | 62 687 bytes: refused before the copy (nothing posted) |
| S3 | 65 000 bytes: refused before the copy |

Mutations. Each one must make `test-datagram-sender` fail:

| Mutant | Change | Caught by |
|---|---|---|
| M1 | A drop is passed on to the client anyway | I3 |
| M2 | The LeaseSet's identity is not compared with the claimed one | D3-5 |
| M3 | Datagram2 prelude = the sender's hash (2.61.0) | D2-3 |
| M4 | Bytes after the gzip member accepted | G2 |
| M5 | FLG ≠ 0 accepted | G1 |
| M6 | `FindLeaseSet` instead of `FindCachedLeaseSet` | I10 |
| M7 | No payload size check in `SendMsgTo` | S2 |
| M8 | A Datagram2 key mismatch falls back to the signature | D2-2 |
| M9 | `Encrypt` called on a LeaseSet without an X25519 key | D3-9 (crash) |
| M10 | Datagram3 without a ratchet session accepted | D3-3 |
| M11 | The option is ignored | I2 |

## Level 2 — stand mode `dg1`

F-8 setup (I2CP and control channel on Unix sockets, no key-ring preload).
Owner sessions build their Encrypted LeaseSet2 (ADR-018,
`inim.requireClientAuthLeaseSet=true`):

- on `srv`: **S** (`srv.keys`, also `inim.requireDatagramSender=true`) and
  **S2** (`dg-s2.keys`, without it: control);
- on `cli`: **C** (`cli.keys`) and **T** (`dg-t.keys`).

C holds the credentials for S and S2, T the one for S (`keyring.set` over
`cli`'s control channel). The probe builds the datagrams as the core would:
one gzip member, FLG = 0; Datagram2 signed with `e1-keyhelper sign` over the
target's hash. Every datagram carries a unique label; a "not delivered"
criterion keeps all four sessions read for 30 s. The F-9 Debug line (one per
checked datagram) exists in the test-hook build the stand uses.

| # | Criterion |
|---|---|
| 0 | No `inim.test.*` option in `srv`'s or `cli`'s config |
| C0 | `srv.log` accepted only S's and S2's LeaseSets (F-12), `cli.log` only C's and T's; S and S2 on every floodfill; the three `keyring.set` ok; C resolved S and S2, T resolved S (result 0, identity = keys file); two-way warm-up C↔S and T↔S completed (a raw datagram each way; corrected, see below) |
| 1 | C → S, Datagram3 with `fromhash` C: reaches S's client; MessageStatus 4 at C; `srv.log` in the window: `F-9: datagram3 from <C>: bound` |
| 2 | C → S, Datagram2 from C signed for S: reaches S's client; status 4; `datagram2 from <C>: bound` |
| 3 | T → S, raw datagram: reaches S's client (S now holds T's LeaseSet); status 4 |
| 4 | T → S, Datagram3 with `fromhash` T: reaches S's client; status 4; `datagram3 from <T>: bound` |
| 5 | C → S, Datagram3 with `fromhash` T: **not** delivered within 30 s; status 4 at C (it left C's router); `datagram3 from <T>: key_mismatch` |
| 6 | C → S, Datagram2 with `from` = T's Destination, signed with C's key: **not** delivered within 30 s; status 4; `datagram2 from <T>: key_mismatch` |
| 7 | C → S, Datagram3 with `fromhash` C after the drops: reaches S's client; status 4; `bound` |
| 8 | Whole `srv.log`: `F-9: datagram sender check on for <S>` once, none for S2; exactly 6 per-datagram F-9 lines: 4 `bound` (3 from C, 1 from T), 2 `key_mismatch` claiming T; a drop report line (`datagram sender check dropped …`) with `key_mismatch` ≥ 1 |
| 9 | Control: C → S2, Datagram3 with `fromhash` T: reaches S2's client; status 4; no F-9 line in the window |

**Setup correction after the first local run (2026-12-10, before delivery).**
Criteria 1–9 are unchanged; C0 gained the warm-up. In the first run every
criterion passed except 2: C's Datagram2 never reached S's check (no F-9
line), and `srv.log` had one `Garlic: Incoming sessions come too often` at
that moment. Until a sender has the receiver's reply, every message it sends
is a New Session, and upstream drops a New Session that arrives within
200 ms of the previous one (`INCOMING_SESSIONS_MINIMAL_INTERVAL`, before any
F-4 or F-9 code). C's first message (criterion 1) had needed 10 s, so it and
criterion 2's arrived together. This is a transport fact for E-3, not an F-9
outcome. The mode now establishes C's and T's sessions with S both ways
before the datagram steps, so those steps test the sender check and nothing
else.

**Second correction (2026-12-10, before delivery).** The second run also
warmed up C↔S2. Criteria 1–8 passed; criterion 9's datagram, sent 70 s after
that warm-up without traffic in between, did not reach S2's client: `srv.log`
had `Flags/static section AEAD verification failed` / `Can't handle
ECIES-X25519-AEAD-Ratchet message` for it, i.e. the receiving router no
longer recognised the session's tag, before any F-9 code (S2 has no check).
The mechanism is not established here; it goes to E-3/E-5 as an observation.
Criterion 9 is again C's first message to S2 (one New Session), as in the
first run, where it passed. Criteria unchanged.

V7: `srv_store_hash` (from `srv.keys`) equals the first F-12 accept line of
`srv.log` (S is created and accepted before S2). V8: markers `OK(dg1): 0:`,
`C0:`, `1:` … `9:` and the probe's `PASS (scenario expectations`.

Not covered on the stand: the `signed` outcome (every sender's LeaseSet
arrives bundled with its first message, so a binding is always possible),
`no_session`, `no_leaseset`, `malformed` and `bad_signature` (Level 1).

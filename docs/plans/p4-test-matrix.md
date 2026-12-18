# Phase 4 — test matrix

Criteria fixed **before the first run** of each work package (plan:
[p4-plan.md](p4-plan.md) §5; spec v0.12 §13 Phase 4). A criterion changes
after its first CI run only with an owner decision, recorded here with the
date. Results: `p4-results.md` (written at each close-out).

Lane L3 (`crates/`). The stand job uses `i2pd-fork/scripts/` read-only.

## WP1 — I2CP and control-channel client (`crates/inim-i2cp`)

**Met** in CI run 50139658594 (commit `27eb5b6`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

No register row closes with WP1: it is the base of WP2 (AC-P1-F03), WP3
(D05, D09, AC-T-06 … AC-T-10, AC-T-31) and WP6 (D07).

### Without the stand (job `core`, every test of the workspace)

| Row | Test | Pass criterion |
|---|---|---|
| U1 | `inim-i2cp` unit tests (`base`, `keys`, `mapping`, `msg`, `client`, `ls2`, `datagram`, `control`) | all pass: I2P base64/base32, CRC-32 check value, b33 round trip; Destination layout as i2pd's `IdentityEx` (padding block repeated 7 + 3 times), other key types refused, keys file round trip and mismatch refused, `Debug` prints the address only; Mapping bytes as the keyhelper writes them, sorted, `=`/`;` refused; every I2CP message the fork uses encodes/decodes, truncated bodies refused, SendMessage over 62 686 bytes refused (F-9 §3 item 7); a router frame over 65 535 bytes refused; plain LeaseSet2 layout and signature; gzip: one member, FLG 0, stored blocks, CRC/ISIZE/NLEN/trailing byte/compressed block refused, 64 KiB limit; Datagram2 signed over the target's hash (replay to another Destination fails), options and offline signatures refused; control: hello, request/response pairing with an event in between, `ok: false` → refused code, `error` frame, event `seq` gap refused, key bytes zeroised after the write |
| V1 | `keyhelper_vectors` | the committed vectors of the stand's `e1-keyhelper` (`tests/vectors/keyhelper.txt`, made by `gen-keyhelper-vectors.sh`): the i2pd keys file loads and is written back byte-equal; identity hash, identity bytes, X25519 public key, b33 address and key-ring id equal i2pd's; SessionConfig, signature and the CreateLeaseSet2 body of a plain LeaseSet2 with two leases are **byte-equal** to i2pd's |
| V2 | `control_frames_match_inimctl` | `hello`, `keyring.set` (with `static`), `allowlist.add`, `subscribe` (with `events`) and `transit.set` frames are byte-equal to the stand's `inimctl.py` |

### On the stand (new job `p4-stand`, `crates/ci/p4-stand.sh`)

Stand: the fork's test-hook router, four loopback routers (`e1-stand.sh`),
I2CP and control channel on Unix sockets on srv and cli. The owner's
Destination is an I2CP session on srv (`inim.requireClientAuthLeaseSet`,
`inim.allowlist`, `inim.requireDatagramSender`); its Encrypted LeaseSet comes
from `e1-keyhelper build-els` (DH client auth for the client's key) until
WP2. The client is an I2CP session on cli (`i2cp.dontPublishLeaseSet`,
`inim.requireDatagramSender`) whose plain LeaseSet2 is built in Rust. Keys
are fresh per run. One test binary, rows in order; a failed row ends the
test (later rows depend on it).

| Row | Pass criterion | Budget |
|---|---|---|
| S0 (`keyhelper_live`) | V1's checks against vectors made by the keyhelper built in this job | — |
| S1 | both control channels answer `hello` v1 with exactly the twelve operations (F-8, F-5, F-6) | — |
| S2 | `subscribe` and `allowlist.add` (allowed = 1) on the owner's Destination; the router asks for a LeaseSet and takes the Encrypted LeaseSet; events `ready` (true) and `leaseset_verified` arrive | 180 s |
| S3 | the client's Rust-built plain LeaseSet2 is taken: the router asks for it and the session reports `ready` (true) as an event (both sessions are subscribed before their first LeaseSet) | 60 + 30 s |
| S4 | HostLookup of the owner's b33 from the client session: before `keyring.set` result ≠ 0 (fail closed, F-11); after `keyring.set` (with the owner's static key) result 0 and the Destination equals the owner's | 30 s per lookup, 3 lookups after `keyring.set` |
| S5 | client → owner Datagram2 delivered and its signature verifies over the owner's hash (verified in Rust); `session_up` with the client's static key, `dir` `in`, on srv | 20 s per send, ≤ 3 sends; event 10 s |
| S6 | owner → client Datagram3 (`fromhash` = owner) delivered | 30 s |
| S7 | a Datagram3 from the client claiming a hash the owner's router does not know is **not** delivered; a genuine Datagram3 sent after it is | 30 + 5 s |
| S8 | `status` of the owner's Destination: `ready`, allowlist enabled with 1 key, `ecies_sessions` ≥ 1 | — |
| S9 | `allowlist.remove` of the client's key: `allowed` 0, `revoked` ≥ 1, `ecies_sessions` before ≥ 1 and after < before; `session_down` with reason `revoked` for that key; a Datagram2 sent after it is not delivered | event 10 s; 30 s |
| S10 | `keyring.remove` on cli returns `removed` true; `transit.get` has `enabled`, `share`, `max_tunnels`, `transit_tunnels`, `congestion`; `unsubscribe` ok on both | — |
| S11 | DestroySession on both sessions → SessionStatus 0 on both (the router then closes each I2CP connection; recorded, not a criterion) | 10 s |

A failed stand **start** is retried once (infrastructure; named in the
results). The tests are not retried.

### Evidence (`crates/ci/p4-evidence.sh`, `runs/<sha>/p4/<run id>-<attempt>/`)

| Check | Rule |
|---|---|
| P1 | `p4-wp1.txt`: exactly the rows S1 … S11, each `PASS` |
| P2 | `p4-test.log`: `keyhelper_live ... ok` and `stand_wp1 ... ok`; no `FAILED`; the stand binary reports `2 passed` |
| P3 | `p4-run.txt`: `stand_started attempts=1` or `=2`; `tests rc=0` |
| P4 | `p4-router.log`: every patch of `i2pd-fork/patches/` applied (`Applying:` count = number of patch files) and the hook symbol present |

## WP2 — Encrypted LeaseSet builder (`crates/inim-els`)

**Met** in CI run 50167011729 (commit `7f64702`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

Criteria fixed on 2026-12-18, before the first run. With the CI run of
record WP2 closes **AC-P1-F03** (the core pads the client list: one bucket,
T = 82) and ADR-018 **C-7** (the `els*` stand modes with the Rust builder).

The builder (ADR-018 C-1 … C-3, ADR-023, E-6):
- inner standard LeaseSet2 signed with the Destination key, flag
  `published-encrypted` (`0x0004`), one ECIES-X25519 key (the session's), at
  most **L_max = 3** leases: the three latest-ending of the router's last
  offer, in the router's order;
- outer layer: RedDSA blinding (sig type 11) for the UTC day of `published`,
  both layers, DH client authorisation; the entries are the authorised
  clients, the **self entry** (the LeaseSet key, so the router reads the inner
  layer, F-12) and **dummies** (DH entries for random keys nobody holds, top
  bit clear like every real X25519 key, so a dummy looks like a client),
  in random order, with entries + leases = **82**: every INIM LeaseSet is
  **3991 bytes** (E-6: 711 + 40·T; 3992 with the store type byte); at most
  78 clients, whatever the number of leases;
- `published` strictly newer than the last one; `expires` =
  min(last lease end, next 00:00 UTC) − `published` (without a lease
  min(600 s, next 00:00 UTC)); no time left → refused.

**Reference.** i2pd's own code, not a re-implementation:
`crates/inim-els/tests/cxx/els-check.cpp` links the fork's `libi2pd.a`
and runs `BlindedPublicKey`, `LocalEncryptedLeaseSet2`, the client path of
`LeaseSet2` and the fork's F-12 constructor. i2pd's random bytes come from an
injected OpenSSL `RAND_METHOD`; both builders draw the same 208 bytes in the
same order (outer salt 32, auth cookie 32, ephemeral key 32, inner salt 32,
RedDSA nonce seed 80). The plan (§5) named `e1-keyhelper build-els` as the
reference; it shuffles the entries and draws randomness itself, so it cannot
give a byte-level vector — `els-check` runs the same i2pd code with the
entries, the time and the randomness given.

### Without the stand (job `core`)

| Row | Test | Pass criterion |
|---|---|---|
| U2 | `inim-els` unit tests of `blind` and `reddsa` | UTC dates (2000-02-29, 2029-12-31 → 2030-01-01, no 2100-02-29) and the next midnight; the blinded secret key's point equals the publicly blinded key, and the key changes with the day; a RedDSA signature verifies as Ed25519 under the blinded key, fails for another message, changes with the nonce seed and is the same for the same seed |
| W1 | `size_is_one_bucket_whatever_the_counts` | 0 … 5 offered leases × 0, 1, 10 and 78 clients: every LeaseSet 3991 bytes, leases = min(offer, 3), clients + self + dummies + leases = 82 |
| W2 | `every_client_and_the_self_entry_open_it_nobody_else` | five clients and the self key open it (Rust `open`) and read the expected inner LeaseSet2 (`published`, `expires`, 80 entries); a stranger → not authorised; another Destination's key fails; one flipped ciphertext bit fails the signature |
| W3 | `c3_rules` | `published` equal to or older than the last → refused, one second newer → built; without a lease 600 s, at 23:58:20 UTC 100 s; with leases the last end, capped at midnight; an ended lease → refused; of five leases the three latest-ending, in the router's order |
| W4 | `client_list_limits` | 79 clients refused with 0, 1, 2 and 3 leases (the cap is 78 whatever the router offers, so a list taken once is always taken); 78 taken with each, entries = 82 − leases; a duplicate key, a client equal to the self key, a key with the top bit set → refused; every dummy has the top bit clear; the self entry has no fixed place |
| W5 | `i2pd_vectors` | the committed vectors (`tests/vectors/els-i2pd.txt`, made by `gen-els-vectors.sh` with `els-check`): blinded public and secret key, subcredential, store hash and b33 for 2026-12-18, 2028-02-29 and 2030-01-01 equal i2pd's; two whole LeaseSets — 2 leases + 80 entries at 08:26:40 UTC, 1 lease + 81 entries at 23:58:20 UTC — **byte-equal** to i2pd's for the same keys, entries, time and random bytes (208 drawn by each); the inner LeaseSet2 equal; `expires` 610 and 100 as i2pd computed; every client and the self key open them, a stranger does not |

### On the stand (job `p4-stand`, `crates/ci/p4-stand.sh`)

| Row | Pass criterion |
|---|---|
| W6 (`live_against_i2pd`, part 1) | `gen-els-vectors.sh` run in the job (fresh keys, fresh randomness, the job's `libi2pd.a`): every check of W5 holds |
| W7 (`live_against_i2pd`, part 2) | a LeaseSet built by `inim_els::build` with the OS's randomness, the current time, 5 clients and 5 offered leases (3 used, 73 dummies): 3991 bytes; i2pd's client path opens it with each client key and the self key and reads the same inner LeaseSet2 as `inim-els`; refuses a stranger; the fork's F-12 check accepts it (no error) with the same store hash |
| W8 (ADR-018 C-7) | `i2pd-fork/scripts/e1-run.sh` modes `els1`, `els2`, `elsdeny`, `elsrevoke`, each on its own stand after the WP1 stand has stopped, with `E1_ELS_BUILDER` = the example `stand-build-els` (the owner's every LeaseSet built by `inim-els`): each mode rc 0, the probe's `PASS`, every criterion of [adr018-test-matrix.md](adr018-test-matrix.md) `OK` (els1 7, els2 5, elsdeny 7, elsrevoke 7) and no `FAIL`; every F-12 accept line of the mode is a LeaseSet in `els-builder.log` with equal `published` and store hash, 3991 bytes, leases + clients + dummies + 1 = 82 (so `els1` resolves an 82-entry LeaseSet, and the republish of `elsrevoke` is one too) |

Without a lease the fork's F-12 refuses every Encrypted LeaseSet2 ("inner
LeaseSet2 expired", the keyhelper's as well, checked with `els-check`): the
router asks for a LeaseSet only once it has a lease, so the stand never sends
one. The builder still makes them (W3) for ADR-024's slot LeaseSet, whose
publication WP4 verifies.

`e1-run.sh` gets one block for W8 (L2 rule: an own block; ADR-018 C-7):
with `E1_ELS_BUILDER` set, `build-els` in DH mode goes to that program and
every other helper call to `e1-keyhelper`; unset — every existing job — the
script behaves as before.

### Evidence (added to `crates/ci/p4-evidence.sh`)

| Check | Rule |
|---|---|
| P5 | `p4-els-live.log`: `live_against_i2pd ... ok`, `1 passed`, no `FAILED`; `p4-run.txt`: `els_live rc=0` |
| P6 | for each of the four modes: `p4-run.txt` `els_mode <mode> rc=0`; `els/<mode>.txt` has the probe's `PASS`, exactly the mode's count of `OK(<mode>)` lines, no `FAIL`, at least one F-12 accept line, and each accept line matches a line of `els-builder.log` (3991 bytes); every line of `els-builder.log` has 3991 bytes and 82 entries + leases |

## WP3 — Transport with lanes (`crates/inim-transport`, `crates/inim-transport-api`)

WP3 comes in three patches (plan §5): **0** the ADR-025 types and the
`inim-i2cp` split, so that WP4 patch B1 and WP3 build on the same types;
**1** the transport of one profile on the stand (D05, AC-T-06 … AC-T-10, the
E-7 restarts at product level, re-resolution, `peer_key_mismatch`, the
revocation order of §7.9 B), with L1 patch 0022 (a remote's LeaseSet key
pinned to the statics A5 gave for it, on every role, and the new F-5 event
`outbound_refused`; ADR-025 amendment item 2); **2** lanes over WP4's placement (D09,
AC-T-31, at the first stand run with both, ADR-025). The criteria of each
patch are written here before its first run.

### Patch 0 — the interface types (job `core`)

Criteria fixed on 2026-12-18, before the first run. No register row closes
with it.

| Row | Test | Pass criterion |
|---|---|---|
| T1 | `destination_from_public_parts` (`inim-i2cp`) | 256 random Destinations: `Destination::from_parts` of the compact form (signing key, identity X25519 key, padding block) rebuilds the 391 bytes and the hash `LocalKeys` builds; `compact()` gives the parts back; a Destination with one padding byte changed (four places) has no compact form |
| T2 | `remote_ref_is_the_local_destination` | the `RemoteRef` of a `DestKeys` has the Destination, hash, b33 (client auth), key-ring id of `LocalKeys`, and the public half of the LeaseSet key as its type-4 static |
| T3 | `keys_compare_and_need_one_x25519_key` | the same keys compare equal (A1 no-op), another LeaseSet key is other keys (A1 refused); no type-4 LeaseSet key or two give none (A1 refused) |
| T4 | `roles_and_order` | F-4 on for lanes only; light tunnels for enrollment and link; lanes 1 … 8 supported, 0, 9 and discovery not; A1 … A6 are state actions; A1, A2, A4, A5, A6 delay sends, A3 and A7 do not (decision 4); F-5 reasons mapped |
| T5 | `bounds_match_their_crates` · `debug_prints_no_secret` | `MAX_CLIENT_KEYS` = `inim_els::MAX_CLIENTS` (78), `MAX_DATAGRAM` = `inim_wire::FRAME_SIZE` (6 571); `Debug` of `DestKeys`, A1 and A5 shows no byte of a secret; `DestKeys` and A1 show the own Destination's address, A5 and `RemoteRef` no remote address or hash (spec §4 "Logging": no contact lists; ADR-025 decision 5) |

Also in job `msrv`: `inim-transport-api` builds on Rust 1.90, and
`inim-i2cp` builds without its feature `client` (no tokio).

**Met** in CI run 50238780248 (commit `7b595d8`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

## WP4 — Contact establishment (`crates/inim-node`, `crates/inim-wire`)

Fixed before the first CI run of each WP4 patch. Plan:
[p4-plan.md](p4-plan.md) §5 WP4 (patches A, B1, B2, C, D). Where WP4's
register rows close is the owner's decision D10 (2026-12-18): AC-T-01 with
the formats (patch A); D01, D02, AC-T-02, AC-T-03 on the simulated network
(patch B1; the register marks them "verified on the simulated network");
AC-T-04 after one stand scenario with the inviter's core restarted during an
enrollment; D03, D04, D06, D08, AC-T-05, AC-T-30 only on the stand over WP3
(patch D). A stand run that later finds a fault in a row closed on the
simulated network reopens that row.

### Patch A — wire formats frozen (job `core`)

ADR-005 "Wire formats (frozen)", ADR-025. Code: `crates/inim-wire`
(`contact`, `text`). Test data: deterministic test identities; the
Destinations are built by `inim-i2cp`'s own key code (`LocalKeys::from_parts`),
so hash, b33 and key-ring id are i2pd's; KeyPackages are opaque test bytes
(the engine validates real ones in patch B1). Closes **AC-T-01** at the
object level (D10).

| Row | Register | Test | Pass criterion |
|---|---|---|---|
| N1 | AC-T-01 | `n1_contact_codec` | ContactCard, Invitation (one-time with and without auto-accept, link with and without expiry), `ENROLL_REQ` and `ENROLL_RESP` bodies (accepted, consumed, expired), `inim.transport.rotate.v1` (new key, applied), `inim.transport.offer.v1`, `inim.card.update.v1` decode to their fields and re-encode to the same bytes (ADR-003 canonical form; the app payloads also through their base64url content); the encoders refuse an invalid object too (no LeaseSet key, a one-time invitation without expiry, a refused code point in a note); `Debug` of an Invitation and a request prints neither secret key nor the unverified name; the X25519 public-key rule: the seven keys of small order (libsodium's blocklist) and their top-bit twins are unusable, 256 real public keys are usable and unusable with the top bit set; at least 80 decode-stage refusals with their category: non-canonical CBOR (non-shortest integer, trailing byte, indefinite map), `v` ≠ 1 (`protocol_mismatch`, checked before the keys), a missing or unknown key at any level, a wrong length of every fixed-size field, a wrong type, an all-zero key, an unusable X25519 public key (top bit set, u = 1, a point of order 8) as `kb`, as the `k` of an offer and of a rotation, and as a type-4 LeaseSet key, LeaseSet keys (`x`) empty, five, unsorted, duplicate type, without type 4, type above 65 535, features empty, unsorted, duplicate, upper case, over 32 bytes, the mode rules (once without `e`, link with `h` = 1, `m` and `h` out of range), `ENROLL_RESP` `c` not matching `s` or not the inviter's, a KeyPackage of 0 or 4 097 bytes, rotate `k` not matching `s`, `q` = 0, text-rule violations in `nm` and `nt` including hidden tag text and a chain of variation selectors (`text`), an Invitation over 1 024 bytes (`too_large`, before decoding) |
| N2 | AC-T-01 | `n2_contact_signatures` | every signed object verifies and its digest is `SHA-256(domain ‖ CBOR of the map without sig)` recomputed by the test; the signer of a request is its card's npub, of a response its `n`; signing with a key other than the object's npub is refused; **every single-bit flip** of a card, an invitation and a request that still decodes (at least 1 000 of them) fails verification; at least 15 signature refusals: flipped `sig`, a field changed under the old `sig`, a domain swap (a card signed as an invitation, a request signed as a card), another signer, a card of another npub inside a request, a nested card's flipped `sig`, `s` out of range |
| N3 | AC-T-01 | `n3_contact_vectors` | `crates/inim-wire/vectors/contact.v1.json` regenerated by the code equals the committed file; every committed valid, refused and validity vector and every URI case gives its stated category in Rust; `crates/ci/contact-vectors.py` (independent, standard-library Python: its own CBOR, BIP-340 from the BIP, the Destination layout of ADR-005) prints `ALL OK`: the published BIP-340 vectors pass (signing and verification), every account's npub, every Destination's 391 bytes, hash, b32, b33 and key-ring id from the compact form, every valid object's fields, canonical bytes, digest, signer and **reproduced signature** (all-zero auxiliary randomness), the payloads' d tags and contents, the request/response bindings (`i`, `n`, `dh` = the invitation Destination's hash, `q` = SHA-256 of the request bytes), the SAS codes, the URI cases, the text cases and the category of every refused and validity vector |
| N4 | **AC-T-01** | `n4_validity` | valid card, one-time invitation (ask and auto-accept), link (with and without expiry) and request accepted; tampered ones rejected (`signature`); expired ones rejected (`expired`): a one-time invitation 61 s after `e` (accepted at 60 s), a link with an owner-set expiry 61 s after it; a link without expiry accepted ten years on; `created_at` 601 s ahead rejected (`future`, accepted at 600 s); a one-time invitation expiring more than 7 days + 60 s ahead rejected (`future`, accepted at exactly that); a request and an updated card created in the future rejected |
| N5 | — | `n5_contact_fuzz` | 200 000 seeded random and mutated inputs (byte changes, bit flips, insertions, truncations of valid encodings) through all seven decoders and, every 16th, the URI parser: no panic; every accepted input re-encodes to itself (never a non-canonical one) |
| N6 | AC-T-01 | `n6_invitation_uri` | base64url round-trips every length 1 … 63 and refuses the empty text; the fixtures' invitation URIs parse back; refused: `=` padding, the standard alphabet (`+`), another path or an upper-case scheme, a trailing space, a line break inside, the empty URI, a length of 1 mod 4, a last character with unused bits set (`uri`), more than 1 366 characters (`too_large`), base64url of something that is not CBOR (`cbor`); the sizes of a one-time and a link invitation are reported (`p3-report.txt`, line `N6 sizes`) |
| N7 | AC-T-01 (`name` of the Invitation) | `n7_text_rules` | the text rule (ADR-005 "Text fields"): 37 texts give the stated result — accepted: Latin, Cyrillic, Arabic, Persian with ZWNJ, an emoji with ZWJ, 64 characters, 64 four-byte characters (256 bytes), a note with line feeds, 256 characters, 1 024 bytes, the flags of England and Wales (tag sequences), an emoji with VS16, an ideographic variant (VS17); refused: RLM, LRM, ALM, RLO, isolates, line and paragraph separators, LF in a name, CR, TAB, DEL, a C1 control, 65 / 257 characters, empty, tag text after a name ("ASCII smuggling"), tags without the black flag, a subdivision flag that is not one of the three recommended, flag tags without the cancel tag (at the end, and followed by a letter), two selectors in a row in a name and three in a note; the sender's cleaning removes tag text but keeps a recommended flag and the first of chained selectors; the sender's cleaning removes exactly the refused code points and leaves a text the receiver accepts unless nothing is left or it is still too long |

Evidence: `crates/ci/core-evidence.sh` C1 lists the seven test names (C2
counts them); C8 requires the `N6 sizes` line in `p3-report.txt`. The MSRV job
builds `inim-wire` with its new dependency (`k256`, already locked) on
Rust 1.90.

**Met** in CI run 50192144451 (commit `7abaac1`; results:
[p4-results.md](p4-results.md)). No criterion changed after its first run.

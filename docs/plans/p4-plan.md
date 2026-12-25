# Phase 4 plan — enrollment and real I2P transport

**Status:** plan (L2, 2026-12-17). Spec v0.12 §13 Phase 4, §6.5, §6.6, §7,
§9.3, §15.1; [ADR-005](../adr/ADR-005-card-invitation-enrollment.md),
[ADR-018](../adr/ADR-018-encrypted-leaseset-construction.md),
[ADR-021](../adr/ADR-021-i2p-transport-binding.md),
[ADR-023](../adr/ADR-023-lanes.md),
[ADR-025](../adr/ADR-025-core-transport-interface.md). Criteria per work package go into
[`p4-test-matrix.md`](p4-test-matrix.md) before that package's first run;
results in [`p4-results.md`](p4-results.md). WP1 complete 2026-12-17
(crate `inim-i2cp`, job `p4-stand`; CI run of record 50139658594). WP2
complete 2026-12-18 (crate `inim-els`, the `els*` stand modes with the Rust
builder; CI run of record 50167011729; closes AC-P1-F03). WP4 patch A
complete 2026-12-18 (contact wire formats frozen in ADR-005, ADR-025 in
force; CI run of record 50192144451; closes AC-T-01). WP4 patch B1
complete 2026-12-19 (one-time invitations on the simulated network through
ADR-025, migration `0004`; rows EN1 … EN9; CI run of record 50348896434;
closes AC-P4-D01, D02, AC-T-02, AC-T-03 on the simulated network). WP3
patch 1a complete 2026-12-19 (fork patch `0022`: remote keys pinned, F-5
event `outbound_refused`; CI runs of record 50369181117 and 50369186993).
WP3 patch 1b complete 2026-12-19 (crate `inim-transport` on the stand,
rows TU1 … TU13 and TS1 … TS10; CI run of record 50471295504; closes
AC-T-08). WP4 patch B2 complete 2026-12-19 (the public link, the
blocklist and the revocation of a contact's access in the node, migration
`0005`; rows LK1 … LK6; CI run of record 50486313452; no register row:
D08 and AC-T-30 close on the stand, D10). WP3 patch 1c complete
2026-12-20 (revocation on the stand over B2's `revoke_contact`, rows
TS11 … TS17; CI run of record 50507866518; closes AC-T-06, AC-T-07,
AC-T-09, AC-P4-D05).
WP3 patch 2 complete 2026-12-20 (lanes: lane 2 on the stand, the retirement
of an emptied lane and the cap in the node, `remote` in E8; rows TU14,
LN1 … LN3, TS18 … TS22; CI run of record 50534702140; closes AC-P4-D09,
AC-T-31). **WP3 complete.**

Phase 4 puts the Phase 3 node (`inim-node`, sans-IO) on the real router:
the core speaks I2CP and the INIM control channel itself, builds its
Encrypted LeaseSets, establishes contacts by invitation or public link, and
two real routers carry the conversation end to end.

## 1. Decisions of 2026-12-17 (owner)

| # | Decision | Where |
|---|---|---|
| D1 | Phase 4 starts before the Phase 1 gate. E-8 needs the owner's tablet and only sets Android defaults (Phase 7); E-8 and the gate review (AC-P1-G04) follow when the tablet is free. Everything Phase 4 uses from Phase 1 is verified (F-1 … F-12, E-1 … E-7, E-9, E-10, Appendix B). | register, dependencies |
| D2 | Enrollment through a separate **enrollment Destination**, not an exception in the router (App. E item 4). Lanes keep a strict F-4 allowlist at all times. | ADR-005 |
| D3 | New feature: a **public contact link** — multi-use, revocable, off by default; requests wait in a queue for the owner's decision; a blocked npub's requests are dropped on every link and, if it is a contact, its access is revoked, while the link keeps working for others. | ADR-005, spec §6.5 |
| D4 | **Lanes**: more peers than one LeaseSet holds (78) go to further Destinations of the profile. | ADR-023 |
| D5 | LeaseSet padding: **one bucket, T = 82** (App. E item 3; L2's recommendation, confirmed by the owner the same day, as the lane cap of 8). Rule: if lookups of an 82-entry LeaseSet fail on the real network noticeably more often than of a 16-entry one (§7 below), the numbers go back to the owner. | spec §7.5 |
| D6 | **Discovery by npub**: an npub alone finds its owner. First start asks, "yes" preselected; agents and headless off by default; switchable at any time. (The mechanism decided this day — an npub-signed record of the owner in four slots — is replaced by D11.) | ADR-024, spec §6.5 |
| D7 | *Cancelled by D11 (2026-12-22):* discovery while the owner is offline through helpers. | — |
| D8 | A router in Rust (for example `emissary`, an I2P router in Rust: NTCP2, SSU2, I2CP and SAMv3) is evaluated **after the app works end to end**, as a later improvement; Phase 4 stays on the i2pd fork | §9 below |

Decisions of 2026-12-18 (owner; recommended jointly by the WP3 and WP4
authors):

| # | Decision | Where |
|---|---|---|
| D9 | A contact request (`ENROLL_REQ`, both modes) carries an optional unverified **name** (≤ 64 characters) and **note** (≤ 256), signed with the request; no kind-0 profile in it. One **text rule** for names and notes (refused control, separator and bidi code points and hidden text — tag characters outside the three recommended subdivision flags, chains of variation selectors, added on the WP3 author's review the same day; removed by the sender's core before signing; display isolated, unverified, links inactive, untrusted for agents); deleted on reject, block and expiry. Limits unchanged. | ADR-005 "Wire formats (frozen)", spec §5.4, §6.5 |
| D10 | Where WP4's rows close: AC-T-01 with the formats (patch A); D01, D02, AC-T-02, AC-T-03 on the simulated network (patch B1; the register says "verified on the simulated network"); AC-T-04 after one stand scenario in which the inviter's core restarts during an enrollment; D03, D04, D06, D08, AC-T-05, AC-T-30 only on the stand over WP3. A stand run that later finds a fault in a row closed on the simulated network reopens it. | §5 WP4, register |
Decisions of 2026-12-22 (owner):

| # | Decision | Where |
|---|---|---|
| D11 | Discovery by npub works by a **request box** instead of a record about oneself, a discovery link and helpers: whoever looks for a person leaves a sealed request in slots that follow from that person's npub, kept there a week ahead; the person reads the own box. A request lives **30 days by default, up to a year** if the seeker chooses. A hub that keeps the box for a seeker who is away stays in **Phase 12**; the format keeps room for it. The open points were left to the first expert's decision of the same day, agreed by the second. | ADR-024 (second edition), spec §6.5, §19 |

## 2. Scope

Register rows: AC-P4-D01 ContactCard, D02 Invitation, D03 Enrollment, D04
credential rotation, D05 allowlist (core side), D06 `transport.offer`, D07
two real routers end-to-end, and new **D08 public contact link**, **D09
lanes**, **D10 discovery by npub**; tests AC-T-01 … AC-T-10 and new
**AC-T-30** (public link), **AC-T-31** (lanes), **AC-T-32** (discovery); AC-P1-F03 (padding, core requirement since ADR-018)
closes with WP2.

Not in Phase 4: full Tier A mesh groups (Phase 8; Phase 4 delivers
`transport.offer` and its policy), messaging reliability beyond what the
Phase 3 node already does (Phase 5), Android (Phase 7), lane compaction,
proof-of-work for link requests.

## 3. Destinations of a profile

| Destination | Count | Lives | F-4 allowlist | Client list | Tunnels |
|---|---|---|---|---|---|
| Lane (ADR-023) | 1 … 8 (default cap) | persistent; lane n > 1 closes 24 h after its last peer | on: its peers' static keys | its peers' client keys | normal (Android: E-8) |
| Enrollment (ADR-005) | 0 or 1 | while one-time invitations are outstanding (one per person looked for among them, up to a year), + 10 min | off | one `ik` per invitation | 1–2 |
| Link (ADR-005) | 0 … 4 (default cap) | until the owner revokes the link | off | its `lk` | 1–2 |
| Slot of a request box (ADR-024) | 8 per npub and UTC day | no session: records put and read through the router (A8, A9, F-13) | — | — | the router's exploratory ones |

Every one is an I2CP session of its own with `inim.requireClientAuthLeaseSet=true`
and `inim.requireDatagramSender=true`; every LeaseSet is built by the core
(ADR-018) and padded to T = 82. On enrollment and link Destinations the
core accepts only `ENROLL_REQ` and the `ACK`s of its own responses and
drops everything else, counted (ADR-005 implementation note 1).

## 4. Shape of the code

| Crate | New or changed | Holds | I/O |
|---|---|---|---|
| `inim-i2cp` | new | I2CP client (messages the fork uses: session, LeaseSet request/creation, HostLookup, SendMessageExpires, MessagePayload, MessageStatus, DestroySession), Datagram2/3 encoding (`f9-datagrams.md` §3), INIM control-channel client (CBOR, `f8-control-channel.md`: `hello`, `keyring.*`, `allowlist.*`, `status`, `router.subscribe` events, `transit.*`) | over a stream it is given (Unix socket on desktop/headless, socketpair fd from `inim_router_*_connect` on Android) |
| `inim-els` | new | Encrypted LeaseSet2 builder (ADR-018 C-1 … C-3): inner LS2, RedDSA blinding (sig type 11), DH client auth, padding to T = 82, `published` rules | none |
| `inim-transport` | new | the transport side of [ADR-025](../adr/ADR-025-core-transport-interface.md) (replaces the async trait of §7.10): sessions of lanes, enrollment and link Destinations with the options of their role, client lists (with `inim-els`), allowlists and key rings applied as the node's desired state, **keys held in memory only**, re-resolution (§7.10), `peer_key_mismatch` (§7.6), the measured order of a revocation (§7.9 B), midnight republish (C-5), re-applying everything after a router restart; transit policy and status are called by `inimd` directly | async, owns the I2CP and control connections |
| `inim-node` | changed | the node side of ADR-025: **creates and stores** (INIM database, migration `0004`) every key of every local Destination, the client lists, allowlists and credentials, each in the transaction of the contact state that needs it; placement in lanes (ADR-023 items 2, 3, 7); enrollment and link-request state machines (ADR-005), cards, invitations, `transport.rotate`, `transport.offer`, `card.update`; `peer_auth` gets lanes and credentials. Contact objects (formats, signatures, text rule) in `inim-wire` | none (stays sans-IO) |
| `inimd` | changed | runs the router (desktop/headless: child process with a generated config, §7.8; ADR-008), connects transport and node | yes |
| `inim-cli` | changed | `invite`, `link create/list/revoke`, `requests` with `accept/reject/block`, `contacts`, `revoke`, `send` (for the end-to-end tests) | via `inimd` |

New crypto dependencies (RedDSA blinding and signing, X25519, ChaCha20,
HKDF) are recorded in `DEPENDENCIES.md` with their versions, as every
dependency is.

## 5. Work packages

**WP1 — I2CP and control-channel client** (`inim-i2cp`).
Verified by unit vectors against the stand's own encoders (`e1-probe.py`,
`inimctl.py --selftest`) and by a Rust test binary on the stand (fork
routers on loopback): create a session, answer RequestVariableLeaseSet with
the stand's `e1-keyhelper build-els` output, resolve a b33, send and receive
Datagram2/3 with the router's sender check, receive F-5 events, run F-1 and
F-4 commands.

**WP2 — Encrypted LeaseSet builder** (`inim-els`).
Byte-level vectors cross-checked with i2pd's own Encrypted LeaseSet2 code
(same keys, same entries, same time, same randomness injected; 2026-12-18:
through a test program on the fork's `libi2pd.a`, `els-check`, because
`e1-keyhelper build-els` shuffles and draws randomness itself — see
[p4-test-matrix.md](p4-test-matrix.md) WP2); then ADR-018 C-7: the stand
modes `els1`, `els2`, `elsdeny`, `elsrevoke` pass with the Rust builder in
place of the keyhelper, and an 82-entry LeaseSet passes F-12 and is
resolved. Closes AC-P1-F03.

**WP3 — `I2pTransport` with lanes** (`inim-transport`).
One lane first, then lanes (ADR-023). Verified on the stand: restart of the
core and of the router keeps every Destination and authorization (the E-7
results, now product level); revocation returns `router_confirmed` only on
`leaseset_verified` (§7.9 B order from E-5); `peer_key_mismatch`; unknown
Destination dropped; re-resolution after session (re)creation and after
00:00 UTC; lanes with a test-only lane size so that a stand of a few
profiles exercises lane 2. Rows: D05, D09, AC-T-06 … AC-T-10 (product
level), AC-T-31. Patches (2026-12-18): **0** the ADR-025 types in
`inim-transport-api` (shared with WP4 patch B1) and `inim-i2cp`'s feature
`client`, the `Destination` from its public parts (complete, CI run
50238780248); **1** `inim-transport`
for one profile on the stand, with L1 patch 0022 (the router opens no
session to a remote's LeaseSet key outside the statics A5 gave for it, on
every role, and reports it by the F-5 event `outbound_refused`: E6 with
nothing sent; ADR-025 amendment item 2; delivered as **1a**, the fork patch
with its own `build-i2pd-fork` run (complete, CI run 50369181117), **1b**, the transport on the stand
(complete, CI run 50471295504; AC-T-08; unauthorized and unknown Destinations, router and core restarts,
re-resolution), and **1c**, the revocation rows over WP4 patch B2's
`revoke_contact` (complete, CI run 50507866518; AC-T-06 revoked, AC-T-07, AC-T-09, D05, the order of
§7.9 B; found 2026-12-19: the node had no revocation of a contact)): D05, AC-T-06 … AC-T-10, the restarts,
re-resolution, `peer_key_mismatch`, the order of §7.9 B; **2** lanes with
WP4's placement: D09, AC-T-31 (at the first stand run with both,
ADR-025; complete, CI run 50534702140: lane 2 on the stand,
the retirement of an emptied lane and the cap in the node, and `remote` in
E8 by the owner's decision of 2026-12-20); **3** the fork patches 0023 (a New
Session taken once and only if recent) and 0024 (a New Session Reply
answered, a revocation that reaches every session of the peer), with stand
row TS23 (CI runs 51283534343, 51283528931; no register row); **4** the fork
patch 0025, which corrects 0024 (an unanswered session is received over, not
sent over, after 15 s; no register row); **5** the fork's base, from i2pd
2.61.0 to i2pd-hardened 3.0.0.1-hardened2, before F-13 (owner decision
2026-12-24; [i2pd-base-3.0.0.1.md](i2pd-base-3.0.0.1.md); CI runs 51476346084,
51476331883; no register row); **6** the fork patches 0026 … 0030: F-13
(`netdb.put`, `netdb.get`), no lookup by a contact's identity hash, and three
corrections found on the way ([f13-netdb.md](f13-netdb.md); CI runs
51544051631, 51544035948; no register row);
**7** A8, A9, E10 and E11 in `inim-transport`, `inimd`'s side of them and the
commands of the search: a person found by npub over real routers
([p4-box-transport.md](p4-box-transport.md); CI run 51602249037; no register
row).

**WP4 — Contact establishment** (`inim-node`).
First step: the exact CBOR keys of every ADR-005 object frozen in ADR-005
and given byte vectors. Then the protocol and its state machines against
the Phase 3 simulated network (every step, every crash point, restarts),
then on the stand over WP3. Rows: D01 … D04, D06, D08, AC-T-01 … AC-T-05,
AC-T-30. Patches (2026-12-18): **A** formats frozen (ADR-005, ADR-025,
`inim-wire` `contact` and `text`, vectors and an independent checker;
AC-T-01); **B1** local Destinations and the ADR-025 actions in the node,
`SimNet` as the transport, migration `0004`, one-time invitations (D01,
D02, AC-T-02, AC-T-03 on the simulated network; AC-T-04 there and in one
stand scenario; complete 2026-12-19, rows EN1 … EN9, CI run of record
50348896434; lane placement by ADR-023 with keys counted, which WP3 patch 2
joins for D09; the bootstrap key's expiry waits for rotation in patch C,
which C1 brings);
**B2** the public link with its queue, limits and
blocklist, and the revocation of a contact's access in the node (§7.9 B
with the typed result of ADR-025, `Node::revoke_contact`; the stand rows
of WP3 drive it) — complete 2026-12-19, rows LK1 … LK6 on the simulated
network, migration `0005`, CI run of record 50486313452; it closes no row (D08 and AC-T-30 on the stand,
D10); **C1** the rotation of the bootstrap credential right after an
enrollment (ADR-005 step 10 as amended by ADR-025 "Capacity of a lane":
one client-list version, the confirmation after E3) and the end of an
unrotated bootstrap key, migration `0006`, rows RT1 … RT5 on the simulated
network, with the owner's amendment of EN1 and EN7 (2026-12-19) —
complete, CI run of record 50519613258; it closes no row (D04 and AC-T-05
on the stand, D10); **C2** `card.update` with the
Destination migration path (AC-T-10's migration part) and
`transport.offer` with its policy (Tier A's offer, the relay of an offer to
its target, the resend; ADR-005 "Implementation notes (patch C2)"), migration
`0007`, rows CU1 … CU5 and OF1 … OF6 on the simulated network —
complete, CI run of record 50639384884 (commit `3975a69`); **C2b** the end
of an unanswered offer (14 days; migration `0008`, row OF7; found by the
first expert after C2 was delivered) — complete, CI run of record 50656747578
(commit `2774432`); it closes no row (D06 on the
stand, D10; AC-T-10 with a migration on the stand, where the router admits
the new Destination by its LeaseSet key); **D** in two patches: **D1** the
node on the simulated network — a refused A5 matched by E8's new `remote`
whenever it comes (after WP3 patch 2; also a refused A6 fails only its own
revocation) and a request sent only after E3 of its lane's list with `kAB`,
for one-time invitations and links, an enrollment's refused A3 sent again
(both owner decisions 2026-12-20; ADR-005 "Implementation notes (patch
D1)"), rows RQ1 and RF1 with the amendments of EN7 and RT4, fixed before
D1's first run — complete, CI run of record 50733391188 (commit
`ae99a3c`); **D2** the same scenarios on the stand over WP3
(`crates/inim-transport/tests/stand_wp4.rs` on the first expert's shared
stand code, `p4-evidence.sh` P11; rows SD1 … SD11), which closes D03, D04,
D06, D08, AC-T-04, AC-T-05 and AC-T-30 (owner decision D10), and AC-T-10
with a lane migrated on the stand — complete, CI run of record 50760431926
(commit `f8b1579`); **D3** (agreed by the two experts after D2, the owner's
decision on what `HELLO` tells contacts of 2026-12-21; ADR-005
"Implementation notes (patch D3)"): `HELLO` when a lane opens and the reset
it brings at the contact, `revoke_invitation` (migration `0009`), a lane
migration that an unanswered offer or link request no longer holds (D2's
finding 2), and one datagram per 250 ms to a cold peer whatever it carries
(after the first expert's stand run of the preliminary D3); rows HL1 … HL4,
IR1, MG1, MG2 on the simulated network, fixed before D3's first run; its
run of record is shared with the first expert's patch 5c on top (rows NE6,
NE7 on the stand) — complete, CI run of record 51124962007 (commit
`7c5512d`); **D4** (2026-12-22; ADR-005 "Implementation notes (patch D4)"):
two people who ask each other at once, a request its sender gave up, and a
revoked contact the router lets through; rows CR1 … CR9, RV1 — complete, CI
run of record 51305656262 (commit `4f004f3`); **D10.1** (2026-12-23;
[ADR-024](../adr/ADR-024-discovery-by-npub.md), second edition; ADR-005
"Implementation notes (patch D10)"; migration `0010`): discovery by npub
through the request box — the frozen format, both sides in the node, the
actions A8, A9 and the events E10, E11 of ADR-025, on the simulated network —
and what a later request of a contact means: an enrollment given up under
way, a contact that asks to be added again; rows BF1, BF2, BK1 … BK4,
BX1 … BX16, CR10 — complete, CI run of record 51442106032 (commit
`398e076`). Then the first expert's part: F-13 in the fork (WP3 patch 6), A8
and A9 in `inim-transport` (WP3 patch 7); then **D10.2** (first expert,
2026-12-24; tests only), on the stand: from npub to messages, and
a contact removed on one side and added again from the same Destination (its
key leaves the allowlist and comes back), rows SB1 … SB10 — complete, CI run
of record 51684346316 (commit `47a629b`); closes AC-P4-D10 and AC-T-32.

**WP5 — `inimd` and the CLI.**
The router as a child process with a generated config (desktop/headless),
its sockets, its start and stop; the CLI commands above. Verified by the
end-to-end runs of WP6. Two patches (2026-12-20): **5a** the router under
`inimd` — generated configuration, reseed options, supervision, restart and
stop ([p4-router.md](p4-router.md); rows RU1 … RU5, RD1 … RD9 with the
fork's router); **5b** the node and the transport inside `inimd` after
unlock, the RPC methods and the CLI commands ([p4-node-host.md](p4-node-host.md);
rows NU1 … NU7, NE1 … NE5 on a stand of their own); **5c** on WP4 D3:
`invite.revoke`, and the rows NE6, NE7 (after an unlock and after a restart,
the texts within 60 s of the lane's first E3, with D3's `HELLO`), one run of
record with D3.

**WP6 — Two real routers end to end.**
(a) Stand: two `inimd` with fork routers on loopback, the whole path —
invitation, enrollment, Welcome, messages both ways, rotation, revocation,
public link with queue, accept, reject and block, lanes; with the E-9
audit (strace) over `inimd` and its router (the D07 carry-over).
(b) The real I2P network: two `inimd` on a CI runner, each with its own
router, reseeded from the real network: enrollment and messages both ways;
the measurements of §7. Row D07.
Two patches (2026-12-25, [p4-end-to-end.md](p4-end-to-end.md)): **6a** the
stand (rows WE1 … WE13, the audit WA1 … WA5), **6b** the workflow `real-net`
— complete, CI runs of record 51731325096 and 51731325288 (commit `99a5009`);
closes AC-P4-D07. **Phase 4 is complete** (2026-12-25).

**Order.** WP1 → WP2 → WP3 → WP5 → WP6; WP4's logic runs on the simulated
network in parallel with WP2/WP3 and joins at WP3. One work package per
patch where possible, each with its own CI run of record and close-out.

## 6. CI

- `build-core` keeps the unit and simulated-network tests.
- A new job runs the Rust stand tests: it builds the fork's test-hook
  router with the existing build steps and uses `i2pd-fork/scripts/`
  read-only (`e1-stand.sh`); Rust code stays under `crates/`. New stand
  modes, if any, follow the L2 rules (own block only). WP2 adds one such
  block to `e1-run.sh` (2026-12-18): `E1_ELS_BUILDER` sends the owner's
  `build-els` to the Rust builder (ADR-018 C-7); unset, nothing changes.
- The real-network job (WP6 b) runs on demand and on a schedule that spans
  00:00 UTC (for the daily window, C-5). Its evidence goes to `ci-evidence`
  like every run of record. (Workflow `real-net`: at a push of a branch
  `l3/p4-wp6*`, by hand, every evening from 20:17 UTC.)

## 7. Measurements on the real network (WP6 b)

| Measurement | Why |
|---|---|
| Lookup success and time of an 82-entry LeaseSet, against a 16-entry one from a test-only setting | D5: one bucket costs ~4 KB and ~5 tunnel messages per lookup; if 82 fails noticeably more often, the owner decides again with the numbers |
| The daily window around 00:00 UTC | ADR-018 C-5: moved to Phase 4 by the owner on 2026-12-15 |
| Time from invitation import to established conversation; from link request to established after acceptance | user-visible numbers for the UI and docs |
| `leaseset_verified` after a republish; revocation `router_confirmed` time | §7.9 B on the real network (E-5 was loopback) |
| Time to find a person by npub; the share of floodfills that keep a request put days ahead, and how many of them are lost in a day | D11, ADR-024: the seven days ahead, the two copies and the three floodfills per slot rest on models |
| Tunnels and enrollment of a router that does not publish its RouterInfo | F-14 (before Phase 7); not in WP6: the fork cannot do it yet, it is measured with the F-14 patch by the same workflow (`real-net`) |

## 8. Risks

- **RedDSA and the layer encryption in Rust** are new code with no library
  doing exactly this: byte vectors against the keyhelper and F-12 at the
  router catch errors (the router refuses a wrong LeaseSet, ADR-018).
- **Real-network flakiness** in CI: the real-network job is not part of the
  stand's pass/fail; its runs are evidence with their own criteria.
- **Battery** of lanes and enrollment/link Destinations on Android: costs
  are known once E-8 has run; Phase 4 runs on desktop/headless.

## 9. Later (after the app works end to end)

- **Router in Rust (D8).** The fork carries 21 patches, several for upstream
  bugs that stay unfixed, and strips most of i2pd. A router in Rust in the
  same process as the core is worth an evaluation once INIM works end to
  end: candidates (`emissary` first), what INIM needs of a router (the F-1 …
  F-12 behaviour, NTCP2/SSU2, floodfill interplay with stock routers,
  Android), interoperability on the real network, maintenance and licence.
  The I2CP and control-channel boundary of `inim-i2cp` is what such a
  router would have to offer, so the core does not depend on the choice.
  The spec keeps "pure-Rust router" under Phase 13+ (§13); this item only
  brings the evaluation forward to when the app works.

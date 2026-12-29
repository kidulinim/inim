# ADR-025: Core ↔ transport interface (sans-IO actions and events)

**Status:** accepted — agreed by the WP4 author (draft) and the WP3 author
(review), 2026-12-18; in `main` with WP4 patch A. The WP3 author checks the
text once more in that patch.

- **Spec:** v0.12 §7.6, §7.9 B, §7.10, §9.1, §9.3.
- **Builds on:** ADR-005 (enrollment and link Destinations), ADR-018 (the
  core builds the Encrypted LeaseSet; C-2, C-3, C-6), ADR-021 (frames,
  `MessageStatus` 5), ADR-023 (lanes), ADR-024 (the request box: A8, A9,
  amendment of 2026-12-23).
- **Used by:** `inim-node` (WP4: enrollment, links, rotation, offers,
  revocation), `inim-transport` (WP3), the simulated network of `inim-node`
  (feature `sim`).

## Question

The node (`inim-node`) is a sans-IO state machine; the transport
(`inim-transport`) is async and owns the I2CP and control connections. With
lanes, enrollment and link Destinations a profile has several local
Destinations, each with its own client list, F-4 allowlist and key ring. Who
creates and keeps their keys, and in which form does the node tell the
transport what to apply?

## Decision

1. **The core is the only source of truth.** Every key of every local
   Destination (Ed25519 seed, the identity's X25519 key, the padding block,
   the LeaseSet encryption keys of §9.3), every client key on a client list,
   every credential held for another Destination and every allowlist entry
   is created by the node and stored in the INIM database (SQLCipher) **in
   the same transaction** as the contact state that needs it, before any
   action carrying it leaves the node (ADR-005, "State machines").
2. **Actions carry desired state, not deltas.** Each action states the whole
   of one item: the complete client list of a Destination, its complete
   allowlist, the one credential for one remote. Applying an action twice
   changes nothing. The transport computes what to send to the router.
3. **The transport keeps secrets in memory only** (zeroized when a
   Destination closes or the transport stops) and writes none of them
   anywhere. After a router restart it re-applies the last desired state by
   itself; the node sees only `DestinationState` events. After a node
   restart (`Node::open`) the node emits the complete desired state of every
   open local Destination again (E-7: after a restart the core's keys and
   options decide everything).
4. **Order.** Per local Destination:
   - a state action (A1–A6) goes to the router only after the router has
     answered the previous state action of the same `id`: for a revocation
     `allowlist.remove` is answered, then `keyring.remove` is sent and
     answered, then the CreateLeaseSet2 of the new client list goes out —
     the order measured in E-5 (§7.9 B: steps 3, 4, then 2). For this
     order A3 counts as answered once its LeaseSet is handed to the router;
     its confirmation is E3 (or E8);
   - a send (A7) waits only for the state actions of its `id` that have a
     fast answer: A1 and A2 (the I2CP session status) and A4, A5, A6 (the
     control channel's answer, about 1 ms in E-5). A3 never delays a send:
     its confirmation takes 6–7 s or more, and a lane would fall silent
     after every client-list change. Where a send depends on a published
     LeaseSet, the node itself waits for E3 (as for ADR-005 step 5). An
     `ENROLL_REQ` therefore leaves after `keyring.set` (A5) and the
     allowlist (A4) are answered, not after a publication. Sends do not
     wait for each other.

   Across Destinations no order is promised; where the protocol needs one
   (a new lane verified before its card is handed out, ADR-005 step 5) the
   node waits for the event.
5. **No labels or npubs cross the boundary.** Client lists are lists of
   public keys; the node keeps which entry belongs to whom (`peer_auth`,
   invitations, requests). Expiry of a bootstrap or invitation key is the
   node's clock: at expiry the node emits a new client list without it.
   So the transport cannot put a contact list even into a log, and an
   expiry is persisted where it is decided.

## Types

| Type | Content |
|---|---|
| `LocalId` | `u32`, assigned and persisted by the node, never reused within a profile |
| `Role` | `Lane { n }` (n = 1 … 8, ADR-023) · `Enrollment` · `Link { link_id: [u8; 16] }`. (`Discovery { slot }`, reserved until 2026-12-23, is gone: the request box of ADR-024 needs no session) |
| `DestKeys` (secret) | Ed25519 seed (32), identity X25519 private key (32), padding block (32) — the Destination is `inim_i2cp::keys::LocalKeys::from_parts` of these — and the LeaseSet encryption keys `[(enc_type, private)]` (§9.3; type 4 = X25519 today), whose public halves are the card's `ecies_static_pub[]` |
| `RemoteRef` | the remote Destination in the compact form of ADR-005 — Ed25519 public key, identity X25519 public key, padding block (96 bytes) — and the expected `ecies_static_pub[]` `[(enc_type, public)]` from its card or invitation. The compact form describes only Destinations of the INIM shape (the padding block repeated 7 + 3 times, as `LocalKeys` builds it); every INIM Destination has it, and any other one is caught by the hash check after resolution (E6). The constructor from public parts comes with WP3's first patch and is tested to rebuild, byte for byte, the 391 bytes `LocalKeys` builds |
| `ClientKey` | an X25519 public key (32) |
| `Kind` | `D2` (Datagram2) · `D3` (Datagram3), chosen by the node's frame layer (§7.4) |

## Actions (node → transport)

| # | Action | Meaning | Answer |
|---|---|---|---|
| A1 | `OpenDestination { id, role, keys: DestKeys }` | create the I2CP session of `id` with the session options of its role (table below). Same `id` and same keys: no-op. Same `id`, other keys: refused, never replaced | E5; E8 |
| A2 | `CloseDestination { id }` | DestroySession, keys zeroized. Unknown or closed `id`: no-op | E5 (`up: false`) |
| A3 | `SetClients { id, version, keys: [ClientKey] }` | the complete client list of `id`. Every key is a usable X25519 public key (ADR-005 "Common rules": top bit clear, not of small order); the node accepts only such keys from the wire, so A3 is not refused for that reason, and `inim-els` stays the last line (E8). `inim-els` always builds T = 82: the self entry (the public half of the Destination's own LeaseSet key, ADR-018), up to 3 leases, up to 78 client keys and dummy entries up to 82 (C-2); the transport republishes (C-5). `version` grows strictly per `id` and is persisted by the node; a version ≤ the last applied is ignored. `published` stays inside the transport (C-3). The transport enforces one bound only, the one of `inim-els`: **78 keys, for every role**. How many invitations an enrollment Destination holds (8) and that a link has one key are defaults of the node, not part of this contract | E3; E8 |
| A4 | `SetAllowlist { id, version, statics: [[u8; 32]] }` | the complete F-4 allowlist of a lane (`allowlist.add` / `allowlist.remove` of the difference). `version` as in A3, its own counter | E4; E8 (role without F-4) |
| A5 | `SetCredential { id, remote: RemoteRef, key: [u8; 32] }` | the key-ring entry of session `id` for `remote`'s b33 (`keyring.set` with `static` = the remote's `ecies_static_pub[]`, so revocation can close its sessions, §7.9 B.3). One credential per `(id, remote)`; a new one replaces the old | E8 on a refusal |
| A6 | `ClearCredential { id, remote_hash }` | `keyring.remove`: the entry is zeroized, the cached LeaseSet evicted, the sessions of the registered static keys closed (F-1; E-5 row 5: it closed a re-opened session). While those keys stay on the allowlist (A6 then A5, the node's reset on `HELLO`) the router sends nothing more over them but still receives over them for 180 s (fork patch 0024) | E9; E8 |
| A7 | `Send { id, to: remote_hash, kind, bytes }` | one datagram from session `id` (the node's `Datagram` with its local Destination added). Re-resolution before sending is the transport's (§7.10): after each session (re)creation before the first send to a remote, on `NoLeaseSet`, after 00:00 UTC. While `id` is down a send is dropped (the frame layer retries); since 2026-12-27 the node hands none over then (ADR-021 item 16) | E2 on status 5; E8 for more than 6 571 bytes or an unknown `id`; other statuses are not reported (the frame layer retries, §7.4) |

**Session options by role** (all roles: `inim.requireClientAuthLeaseSet=true`,
`inim.requireDatagramSender=true`; the LeaseSet is always built by the core):

| Role | F-4 allowlist | Tunnels |
|---|---|---|
| Lane | on | normal (Android: E-8) |
| Enrollment | off | 1–2 |
| Link | off | 1–2 |

*Added 2026-12-25 with fork patch `0035`:* a link also has `inim.quietMove=true`:
when the device comes into another network, its next LeaseSet is there when it
was due anyway ([network-changed.md](../plans/network-changed.md) §3a).

On enrollment and link Destinations the node accepts only `ENROLL_REQ` and
the `ACK`s of its own responses and drops everything else, counted
(ADR-005, implementation note 1); the transport does not filter.

## Events (transport → node)

| # | Event | Meaning | Node call |
|---|---|---|---|
| E1 | `Datagram { id, from: hash, kind, bytes }` | a datagram whose sender the router proved (F-9, `inim.requireDatagramSender`); a Datagram2's signature is also verified by the transport over **this** Destination's hash (the receiver's check caught upstream bug U1, WP1 mutation M2) | `on_datagram(id, from, bytes, now)` |
| E2 | `SendRefused { id, to }` | I2CP `MessageStatus` 5: the F-4 allowlist of `id` does not hold `to`'s key (patch 0021) (see amendment item 2) | `on_send_refused(id, to, now)` |
| E3 | `LeaseSetVerified { id, version }` | the **highest** client-list version of `id` confirmed so far (lower ones are implied): a LeaseSet was verified (F-5) whose `published` ≥ that of the first LeaseSet built with this version (C-6). This is `router_confirmed` of §7.9 B.7. It may come again after a reconnection to the router; the node handles it idempotently | `on_leaseset_verified` |
| E4 | `AllowlistApplied { id, version, sessions_closed }` | the router answered A4; `sessions_closed` is the `revoked` field of the `allowlist.remove` answer (the sessions it revoked; `ecies_sessions` counts every session of the Destination). 0 when nothing was removed | `on_allowlist_applied` |
| E5 | `DestinationState { id, up }` | the session is ready (its first LeaseSet taken) or down (session ended; the router or the control connection gone — then for every `id`, and the transport re-applies on reconnection) | `on_destination_state` |
| E6 | `PeerKeyMismatch { id, remote_hash }` | a resolved LeaseSet of a remote whose Destination hash differs from its `RemoteRef`, or whose encryption keys are not all in its `ecies_static_pub[]` (§7.6): nothing was sent to it (see amendment item 2) | `on_peer_key_mismatch` |
| E7 | `SessionDown { id, static_key, reason }` | F-5 `session_down` (for example `revoked` by F-4): counted, shown in diagnostics | `on_session_down` |
| E8 | `Refused { id, action, version, reason, remote }` | the transport or the router refused an action: A1 with other keys than the open session; A3 with more than 78 keys or refused at the router (F-12); A4 for a role without F-4; A7 longer than 6 571 bytes or for an unknown `id`; an operation the control channel answered with `ok: false` (its code is the `reason`). `action` names A1 … A7, `version` is set for A3 and A4, `remote` for A5 (the remote's hash), A6 (`remote_hash`) and A7 (the target) — amendment of 2026-12-20. A lost connection is not a refusal (E5). **A refused LeaseSet:** the transport never publishes an older client list instead (that would give a revoked contact its access back); it hands the refused version over once more with a newer `published`, in case the refusal was one of time (C-3); refused again, the Destination stays down (E5 and E8) until the node sends a new A3 | `on_refused` |
| E9 | `CredentialCleared { id, remote_hash, existed, sessions_closed }` | the answer to A6: `existed` = `removed` of `keyring.remove`; `sessions_closed` = before − after of its `ecies_sessions`, the only count `keyring.remove` gives | `on_credential_cleared` |

The typed revocation result of §7.9 B.7 is put together by the node:
`applied` and `sessions_closed` from E4 and E9 (their `sessions_closed`
added), `router_confirmed` from E3; until E3 it is `pending`, and an E8 for
any of its actions makes it `failed`. Without E8 a refused action would
leave the node `pending` for ever (§7.10 requires "requested",
"router-confirmed" and "failed" to be told apart).

*Added 2026-12-25 (the second expert's question):* when the router answers
`unknown_dest` to A4, A5 or A6 though our session with it stands, the session is
as good as lost: E5, a new connection, and the action runs again, as after any
break. So a revocation goes through by itself whatever the cause (one was the
fault fork patch `0036` mends). Once a minute for a Destination; a second time
within it is an E8.

## Capacity of a lane (ADR-023)

A lane's client list holds at most **78 keys**, and the node counts keys,
not contacts: a placed contact, a pending outgoing link request (the
bootstrap key for the link owner, up to 14 days) and an imported
invitation's bootstrap key each take one.

A credential rotation (ADR-005 step 10) therefore must not need a second key
for the same peer, or a full lane could not rotate its last contact. The
WP4 rotation patch replaces the old key by the new one in **one client-list
version**. Example: Bob owns the lane, Alice replaces her key for it.

- Bob sends the confirmation in MLS only after E3 for the new version, so
  that Alice, once switched, finds the new LeaseSet at the floodfills at
  once.
- Alice keeps the old key until the confirmation arrives, then replaces it
  with A5.

Until Alice has switched, her new lookups of Bob's LeaseSet fail; her live
session and her cached copy carry the traffic, and the frame layer retries.
The direction Bob → Alice does not depend on it, so the confirmation always
arrives. The bootstrap key, whose private half crossed the network, is gone
at once instead of after an overlap of two keys.

Rejected: one spare slot per lane (77 per lane: the 624 contacts the owner
confirmed would become 616); a 79th key while the LeaseSet has two leases
(`inim-els` keeps 78 for any number of leases, so a list that passed once
always passes).

Until that patch, ADR-005 step 10 stands as written; the patch amends it
and spec §6.5 step 8. Verified by AC-T-05 on the stand with a full lane
(78 keys) and a send from Alice inside the window.

## Persistence (node; migration `0004`, WP4)

Local Destinations (id, role, keys, created, closed), client lists and
allowlists with their versions, credentials per `(local, remote)`, all in the
INIM database; the keys are protected by SQLCipher like `identity` (§9.3).
Nothing of this is stored by the transport.

## Simulated network

`SimNet` implements this contract in memory: sessions per local Destination,
client lists with versions (a credential works while its key is on the
remote's current list; an optional cache lag models E-5), F-4 in both
directions on lanes, key rings per session, router-proven senders,
`MessageStatus` 5, refusals (E8) and their order. The WP4 tests drive the
node through the same actions and events the stand uses, so the node code
under test is the one WP3 runs.

As built in WP4 patch B1 (2026-12-18; `crates/inim-node/src/sim.rs`): the
node's `take_actions` are applied to its sessions and the answers go back
through `on_transport_event` at once, or after a publication delay (E3) and
a delay to the first lease (E5) a test sets; a remote is resolved by its
b33 (signing key), decrypted only with a key on its **published** list,
then checked against the `RemoteRef` (hash, LeaseSet key: E6, nothing
sent); E2 before sending (amendment item 2; the order of a send in full:
amendment of 2026-12-19, item 2); the receiving lane's F-4 drops
silently. A node that crashes loses its sessions, as `inimd` loses its I2CP
sessions when it dies, and opens them again from its database. The cache
lag of E-5 is left for the revocation patch. The Phase 3 tests keep their
peers authorized by a hash alias (`add_peer`): their datagrams travel
between the nodes' lane 1 as in Phase 3, with the same random draws, and
bypass the checks; nodes made with `SimNet::unpaired` know nobody and all
their traffic passes the checks (rows EN1 … EN9).

## Consequences

- WP3: `inim-transport` implements A1–A7 and E1–E9; `inim-i2cp` gets the
  feature `client` (default on; `inim-node` uses it with
  `default-features = false`, `keys` and `base` only) and the constructor of
  a `Destination` from its public parts.
- WP4: `inim-node` gets local Destinations (`on_datagram` and `Datagram`
  name the local Destination; lane 1 is the Phase 3 default), emits the
  actions and handles the events (patch B1); `SimNet` implements the
  contract. As built (2026-12-18): `Node::take_actions` replaces
  `take_datagrams` (A1 … A7 in order, a datagram is `Action::Send` from the
  lane of its peer), `Node::on_transport_event` takes E1 … E9 and calls
  `on_datagram(id, from, bytes, now)`, `on_send_refused(id, to, now)`,
  `on_leaseset_verified`, `on_allowlist_applied`, `on_destination_state`,
  `on_peer_key_mismatch`, `on_session_down`, `on_refused`; `Node::open`
  emits the complete desired state of every local Destination before
  anything else (decision 3).
- p4-plan §4: keys, client lists, allowlists and credentials belong to
  `inim-node`; `inim-transport` holds them in memory and applies them.

## Amendment of 2026-12-18 (WP3 author, patch 0)

1. **Where the types live.** A1 … A7, E1 … E9 and their types are the
   crate `inim-transport-api` (data only, no I/O, no async, no engine):
   `inim-node` emits them, `inim-transport` applies them. A1 is
   `Action::OpenDestination`, …, E9 `Event::CredentialCleared`; the refusal
   reasons of E8 are `Refusal`, the reasons of E7 `DownReason`. The order of
   decision 4 is `ActionKind::is_state` and `ActionKind::delays_sends`.
2. **MessageStatus 5 is not only F-4, and how E6 is found** (§7.6). In
   i2pd a send gets status 5 when the router has no routing session for
   the remote — F-4's outbound refusal of patch 0021 — and also when it has
   **no outbound tunnel or no lease of the remote that has not expired**
   (`I2CPDestination::SendMsg`). The second is transient, and the node
   ends application messages on E2 (ADR-021 item 8). Nor does a status
   say which key the router refused, or for which remote. So:
   - **E2** only when the allowlist of `id` (A4, the node's own decision)
     does not hold every type-4 static of the remote. The transport checks
     this **before it sends**: E2 comes without a send and without waiting
     for the router (the node's `SimNet` does the same). An enrollment or
     link Destination has no allowlist and gives no E2. Any other status 5
     is not reported: the frame layer retries, and the transport looks the
     remote up again before its next send.
   - **E6, the Destination hash**: after each resolution, against the
     `RemoteRef`, before anything is sent, on every role.
   - **E6, the LeaseSet key**: of a remote's LeaseSet keys the router keeps
     and encrypts to one, the one it picks (i2pd keeps no other); that key
     is the one checked. WP3 patch 1 adds an L1 patch (0022, INIM policy
     like 0021, not for i2pd-hardened): with the session option
     `inim.pinRemoteKeys=true`, which the transport sets on every session,
     the router opens no session, new or
     existing, to a remote whose picked key is not among the statics A5
     gave for that remote (`keyring.set`, field `static`), and an F-5 event
     `outbound_refused` gives the remote's hash, the refused key and the
     reason (`allowlist` for patch 0021, `pinned` for 0022). A refused key
     not in the remote's `ecies_static_pub[]` is E6. Nothing was sent, on
     every role. F-5 `session_up` is not used for E6: it names no remote,
     and for an outbound session it comes only with the remote's reply.
3. **A3 before the first lease.** A session that has no lease yet cannot
   publish (F-12 refuses a LeaseSet without a lease). A3 is then kept and
   counts as answered for decision 4; its LeaseSet goes out with the
   router's first RequestVariableLeaseSet.

## Amendment of 2026-12-19 (WP3 author, patch 1b: as built)

1. **One task per local Destination**, with its own I2CP connection and
   its own control-channel connection (the router sets no limit on
   either); the logic is a sans-IO core (`inim-transport` `core`), the task
   only moves bytes. A lost connection is E5 down for that Destination;
   the task reconnects with a backoff of 1 s doubling to 10 s and applies
   the last desired state: the applied allowlist in the new session's
   options (`inim.allowlist.key.nnn`, no gap), `subscribe`, every
   credential (`keyring.set`) before anything else, the client list in the
   first LeaseSet; a state action that was in flight runs again. A
   CreateSession refused (for example a duplicate while the router still
   ends the session of a closed connection) or unanswered for 15 s is a
   lost connection.
2. **The order of a send**, fixed with the WP4 author (`SimNet` follows
   it): E8 (`UnknownId`, `TooLarge`, `UnknownRemote`) → E2 (amendment
   item 2) → the Destination down: dropped, counted → a HostLookup of the
   remote's b33 (F-11) → the LeaseSet decrypted with the A5 key (if not,
   nothing is sent or reported, as `NoLeaseSet`) → E6 by hash → the send;
   then the router's pinning (patch 0022: E6 by `outbound_refused`) and
   the receiving lane's F-4 (dropped there). Every send looks the remote
   up first: the router answers from its cache at once, or asks the
   floodfills by the blinded store hash. So the router never looks a
   contact up by its identity hash (§7.10, E-7 finding 3; stand row TS8),
   and "after (re)creation, on `NoLeaseSet`, after 00:00 UTC" holds by
   itself. After a failed lookup, sends to that remote are dropped for
   5 s without a new lookup. A send while the session is being
   (re)created waits for it; one while the router is away is dropped (the
   frame layer retries).
3. **E5 up** is reported when the session is up and the router has taken
   a LeaseSet of it, read back with `subscribe` (its snapshot's
   `leaseset.published`) 1.5 s after the hand-over. The same read-back
   finds a refused LeaseSet (F-12 refuses with a log line only): handed
   over once more with a newer `published`, refused again it is E8
   `LeaseSetRefused` and the Destination is down until a newer A3.
4. **Versions.** A3 and A4 with a version ≤ the applied one are ignored and
   answered at once (nothing waits on them); E3 reports the highest
   verified version, never a lower one, and comes again after a
   reconnection.
5. **Refusals of A5** (with the WP4 author): no type-4 key in the
   `RemoteRef` → `NoX25519Key`; more than 16 keys (the limit of
   `keyring.set`'s `static`) → `TooManyKeys`. A3 is also checked before the
   transport takes it: more than 78 keys → `TooManyKeys`; a key with the top
   bit set, of small order, repeated or equal to the Destination's own
   LeaseSet key → `BadKey`.
6. **A6 for a remote the transport does not know** (for example A6 again
   after a restart of the core, before its E9 arrived): E9 with `existed:
   false`, `sessions_closed: 0`, without the router (a new session's key
   ring is empty).

## Amendment of 2026-12-20 (owner decision; WP3 patch 2)

E8 gains `remote: Option<DestHash>`: for A5 the hash of its `RemoteRef`,
for A6 its `remote_hash`, for A7 its target, `None` for A1 … A4
(`Action::remote`). The transport and the simulated network fill it; the
coordinator's `UnknownId` too.

Why: the node could not tell which A5 a refusal answers (A5 has no event
when it succeeds), and WP4 patch C1 matched a refusal of a rotation's A5
to the rotation by time (an A5 of the rotation on that lane in the last
30 s). An A5 handed while the router is down is run by the transport only
after the reconnection (20 – 40 s for a router restart, plus up to 10 s of
backoff), so a refusal could come later than 30 s: the node would take the
holder as switched while the router's key ring kept the old key, and once
the owner removed that key and the cached LeaseSet expired the contact
would be cut. Matching by `remote` holds however late the refusal comes.
The node uses it from WP4 patch D (which also matches a refused A6 of a
revocation by it); patch 2 only adds the field. Proposed by the WP3
author, agreed by the WP4 author, decided by the owner on 2026-12-20.

## Amendment of 2026-12-23 (WP4 patch D10; the experts' decision of 2026-12-22)

The request box of ADR-024 needs the router's network database, not a
Destination. Two actions and two events, in types of their own
(`NetdbAction`, `NetdbEvent`, `inim-transport-api` module `netdb`):

| # | Action | Meaning | Answer |
|---|---|---|---|
| A8 | `Publish { token, seed, published, expires, payload, kind, floodfills }` | puts `payload` (3 851 bytes) under the standard outer layer of a type-5 LeaseSet — salt, `ELS2_L1K` from the subcredential and `published` —, signs it with the key of `seed` blinded for the UTC day of `published`, and sends it to the `floodfills` nearest of `kind` (`i2pd` or `java`) for that day | E10 |
| A9 | `Fetch { token, seeds, day, kind, floodfills }` | asks the `floodfills` nearest of `kind` for the records of each seed (at most 8) on the UTC day `day` (days since 1970-01-01), all of them, without stopping at the first answer | one E11 per seed |

| # | Event | Meaning | Node call |
|---|---|---|---|
| E10 | `Published { token, sent }` | sent to `sent` floodfills — **sent, not stored**: a Java floodfill confirms a record it refuses. Whether it is kept the node finds out by A9 | `on_netdb_event` |
| E11 | `Fetched { token, slot, day, copies, asked, answered_none }` | `slot` is the seed's index in A9; `copies` every different record as `(published, payload)`, the outer layer taken off, whatever `published` says; one that does not open with the seed's keys is left out. `asked` floodfills were asked, `answered_none` of them answered that they hold none | `on_netdb_event` |

1. **They belong to the profile.** No `LocalId`; they wait for none of
   A1 … A7 and none waits for them. The node hands them out with
   `Node::take_netdb_actions`.
2. **`seed` and `payload` are opaque** to the transport and appear in no log
   and no `Debug`: whoever has a table of seeds knows from one which npub is
   meant. No npub crosses the boundary (decision 5).
3. **Tunnels.** Exploratory ones, never a lane's (a lane's inbound gateway
   stands in its LeaseSet, and a contact with a floodfill could tie the lane
   to somebody else's npub); a pair picked anew for every A8 and A9, so that
   two of them do not show that one node sent both.
4. **Zeros, not silence.** An action that cannot be carried out — no router,
   no floodfill of that kind known — is answered with `sent` or `asked` 0.
   One under way when the router's connection is lost may stay unanswered:
   the node gives an answer 90 s.
5. **Neither the router's cache nor its LeaseSet lookups** take part: a
   record is not parsed beyond its outer layer, and is not kept.
6. **In the router** (F-13, fork patch `0029`, 2026-12-24;
   [f13-netdb.md](../plans/f13-netdb.md)): the pair of note 3 is built for the
   action and closed after it, and carries nothing else. The floodfills are
   looked for with a random hash that lies near the slot today; the slot's
   own hash reaches only the floodfills asked for it. `asked` counts those
   asked for the slot, also one asked instead of a silent one, so it can be
   above `floodfills`. An answer comes within 60 s.

7. **In the transport** (WP3 patch 7, 2026-12-24;
   [p4-box-transport.md](../plans/p4-box-transport.md)): every action is
   answered, also one under way when the router is lost (note 4 allows
   silence, the node's 90 s stay as the last resort), and at most 86 s after
   it was handed over. An action waits up to 24 s for its turn (eight run at
   once) and for a router. E11 come slot by slot, as the router has them. A
   copy that does not open is counted neither in `copies` nor in
   `answered_none`, and zeros mean `answered_none` 0 too: nobody was reached.
   A payload of another length than 3 851 bytes is not sent.

The simulated network answers A8 and A9 by the rules measured on the
floodfills' code (`inim_node::sim_netdb`); the box is off by default.

## Specification (proposed for v0.12)

- **§7.10:** the async trait `I2pTransport` is replaced, as the shape of the
  boundary, by the actions A1–A7 and events E1–E9 of this ADR. Its rules
  stay: re-resolution, refusal of a remote LeaseSet without DH client auth,
  "requested" / "router-confirmed" / "failed" (E3, E4, E9 / E8),
  `router_confirmed` only on `leaseset_verified`. `set_transit_policy` and
  `status` do not go through the node: `inimd` calls the transport directly.
  A pure-Rust router may replace the fork only if it satisfies this contract
  and the Phase 1 test suite (unchanged).
- **§7.9 B.7:** the typed result is put together from E3, E4, E8 and E9 as
  above.
- **§9.1, §9.3:** the INIM database holds the local Destinations' keys,
  their client lists, allowlists and the credentials; the transport keeps
  them in memory only.
- **App. D:** ADR-025 added.

## Verification

- WP4 (simulated network): every WP4 row runs through A1–A7 and E1–E9,
  including refusals (E8) and the order of decision 4.
- The first stand run with WP3 and WP4: the same scenarios on the stand
  (AC-T-04 restart scenario, D03, D04, D06, D08, D09, AC-T-05 with a full
  lane, AC-T-30, AC-T-31).

## Amendment of 2026-12-28 (spec v0.13 §7.10, ADR-026)

For streams, implemented with Phase 9. Two actions and one event, for a lane:

| # | | Meaning |
|---|---|---|
| A10 | `SetStreamPeer { id, remote, own_seed, peer_key }` | this contact may use streams on this lane; keys in memory only, zeroized. The same values: no-op; new keys: old connections are closed. After A5 for the same remote, and again at every opening of the lane |
| A11 | `ClearStreamPeer { id, remote_hash }` | forget the keys, close the connections without a packet. A revocation sends it before A4 and A6; so does a contact's move to another address, for the old one. Not at the reset a `HELLO` brings (A6, then A5): the connections outlive that |
| E12 | `StreamPeer { id, remote_hash, state }` | `ready` · `connected` · `idle` · `refused` with a reason: 1 another key, 2 another version, 3 no answer, 4 no place for a connection, 5 a fault. For 1, and for nothing else, the node sends its own stream key with `h` (§7.11, Keys); the rest is for the status display |

The bytes of streams do not cross this boundary: they go from the lane's task to
`inim-stream`. Units on port 1 from a remote without A10 are dropped before they are
parsed, counted and not answered. A4 … A6 stop stream units like every other.

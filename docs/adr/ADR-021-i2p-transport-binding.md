# ADR-021: INIM I2P transport binding for Marmot

Status: **accepted for Phase 3** (lane L3, 2026-12-14) — items 1–6 below
decided (item 2 by E-10, the others in
[p3-binding.md](../plans/p3-binding.md)); implemented in `crates/inim-wire`
and `crates/inim-node`, verified by the Phase 3 matrix
([p3-test-matrix.md](../plans/p3-test-matrix.md),
[p3-results.md](../plans/p3-results.md)). The E-0 stand-in it replaces is
described below for the record.

## Context
Marmot v2 separates the protocol from its transports: a transport binding
says how group messages and Welcomes travel, how they are identified and
de-duplicated, and what the host does around publication
(`marmot-protocol/marmot` `transports/README.md`, read at `487afcd1`). The
Nostr binding (relays, `0x8004` routing component, gift-wrapped Welcomes) is
never used by INIM (spec §1, ADR-020). INIM defines an I2P binding.

## What E-0 fixed (implemented in `crates/inim-mls`, tested)

- **Envelope**: the MLS message bytes are the payload, unchanged; the
  engine's `TransportEnvelope::GroupMessage{transport_group_id}` is the MLS
  group id (INIM never installs a routing component that would change it);
  `TransportEnvelope::Welcome{recipient}` carries the invitee's account id.
- **Ids**: a group message's transport id is
  `SHA-256("INIM/i2p/msg/v1" ‖ len ‖ ciphertext)` — content-derived, so a
  retry of the frozen bytes has the same id and receivers de-duplicate it
  (`Ignored{Duplicate}`, E0-4a); a Welcome delivery's id was
  `SHA-256("INIM/i2p/welcome/v1" ‖ local id ‖ recipient ‖ ciphertext)`
  (Phase 3 drops the local id, which the receiver cannot know).
- **Welcome confidentiality**: the Welcome ciphertext travels raw inside the
  end-to-end encrypted, destination-authenticated I2P session to the invitee
  (spec §6.5 step 5); no extra seal. (The engine's `InboxSealed` path stays
  available if a hub or relay ever stores Welcomes for others.)
- **Endpoints**: one fanout endpoint per recipient. E-0 uses the member id;
  Phase 3 maps it to the member's I2P Destination from `peer_auth`.
- **Host contract** H1–H5 (ADR-007): freeze before send, confirm on the first
  ACK, ACK after ingest, restart, scheduler duties.
- **No Nostr transport code**: no `transport-*`, relay, pool, SDK, session or
  app crate; no async runtime in the engine closure (E0-1b).

## Decided for Phase 3 (2026-12-14; details in p3-binding.md)

1. **Frames** (§6.3, ADR-003 profile): CBOR map `v`, `t`, `id`, `fr`, `b`;
   `EVENT` body `{k: 0 group | 1 Welcome, g: group id (k = 0), m}`; for a
   Welcome `m` is the MLS Welcome bytes; for a group message `m` is the MLS
   message wrapped under its epoch: `nonce(12) ‖ ChaCha20-Poly1305(key, nonce, mls, "inim/i2p/group-wrap/v1")` with key = the epoch's `MLS-Exporter("marmot", "group-event", 32)` (the key the engine gives every peeler) and nonce = the first 12 bytes of `SHA-256("inim/i2p/group-wrap/nonce/v1" ‖ key ‖ mls)` (added 2026-12-15). The
   engine's peeler contract requires that layer: a message sealed under an
   epoch or branch the receiver has not adopted must fail to peel, so that
   the engine keeps it and tries it against its candidate branches
   (`TransportDeferred`); without it such a message failed inside MLS for
   good (p3-results finding 1).
   Transport ids are **recomputed by the receiver** from `m` (Welcome:
   `SHA-256("INIM/i2p/welcome/v1" ‖ u64be(32) ‖ recipient ‖ u64be(len) ‖ m)`,
   recipient = the receiver's own account id); the `EVENT` frame id is the
   first 16 bytes; a body whose recomputed id does not match is dropped
   without ACK. Frames from a Destination that is not a peer are dropped
   before parsing (Phase 4 may admit MLS-protected `EVENT`s from an unknown
   Destination for migration, ADR-005).
2. **Size** (E-10): no datagram above **6 571 B** leaves the node; larger
   frames are fragmented (≤ 64 fragments, ≈ 418 KB); reassembly 8 frames per
   peer, 4 MiB, 120 s.
3. **ACK levels** (what they say of a group message and what confirms a
   commit: amended by item 11, 2026-12-24): RECEIVED per fragment
   (selective retransmit) and for
   `PING`; DELIVERED only after `ingest`/`join_welcome` returned and the
   INIM side was projected; **H2 confirms on DELIVERED only**. DELIVERED
   carries `[epoch, 8 bytes of SHA-256("INIM/epoch-diag/v1" ‖
   exporter("marmot/group-event"))]`; a sender counts `epoch_mismatch`.
   Not acknowledged (the sender retries): engine errors, `ResourceRefused`
   (dropped unpersisted at a retention cap), and a group message for a
   group not joined yet (`Ignored{UnknownGroup}` — its Welcome is still on
   the way; found by V1b). `TransportDeferred` is acknowledged since
   2026-12-15: the engine keeps it durably (a `PeelDeferred` row, up to 32
   epochs or 30 days) and processes it once it can open it, as a relay
   holds what it cannot read (with the group wrap of item 1 a message of a
   later epoch than the receiver's is `TransportDeferred`).
4. **KeyPackages**: `KP_FETCH` / `KP_RESP` over the authorized session, a
   fresh KeyPackage per peer, idempotent by request id, ≤ 2 unconsumed per
   peer, never published; checked by the requester (identity = the peer's
   npub, Current profile, current capabilities, unexpired, no `0x8004`). The
   engine's KeyPackages are last-resort ones that OpenMLS keeps after a
   join, so the issuer deletes the one a joined Welcome names (its
   KeyPackageRef is in the Welcome's group secrets). *Since 2026-12-24
   (item 12):* one that a Welcome came for, joined or not, is not given out
   again; of two that none came for, the one given out longest ago is.
5. **Retry**: first after 3 s, ×2, ±20 % deterministic jitter, cap 10 min;
   Datagram3 first, Datagram2 on the first retry, alternating; a cold peer
   gets one unit, then the next on its ACK or after 200 ms; window 8;
   retries resend only fragments not RECEIVED. Secondary targets 14 days
   after the first ACK, then abandoned; targets of members who left are
   abandoned for application messages, while a commit keeps them until
   `sync_window` (added 2026-12-16: p3-results.md finding 9c — a member
   removed on our branch while it sat on a rival one learns of it only
   from our commits); `KP_FETCH` gives up after 6 attempts
   (`kp_unavailable`). *Since 2026-12-24 (item 12):* a commit stays owed to
   whoever is still a member, also after 14 days; a `KP_FETCH` for an
   invitation or a founding does not give up; a silent peer is asked with two
   units, not with everything. *Since 2026-12-25 (item 13):* 3 s, ×2 and the
   window of 8 are for a way that nothing is known of; then both follow the
   round trip, and what gives up needs the time as well as the attempts.
   To a silent peer (nothing heard since its oldest waiting frame's last
   attempt) retries keep send order, and when it is heard again every
   waiting frame is resent at once in send order (added 2026-12-15:
   p3-results.md finding 1, case B; rows B6, V3).
6. **Conformance**: binding vectors `crates/inim-wire/vectors/wire.v1.json`
   checked by an independent Python decoder; BIP-340 vectors; the Marmot
   kind-1210 example; the engine's conformance snapshots as the oracle; the
   MDK `current-profile-required-set/v1` vector replayed over the binding;
   the transport checklist in [transport-i2p.md](../transport-i2p.md).
   Marmot byte vectors (AC-T-22, added 2026-12-16): MDK `v0.23.0` ships no
   byte vectors for KeyPackages, Welcomes, group messages or account proofs
   (its rules keep OpenMLS protocol bytes out of fixtures); the Marmot spec
   at `487afcd1` has one for INIM's profile, the account-identity-proof v2
   signing vector (row X5); the MLS layer's are the RFC 9420 interop vectors
   the locked OpenMLS revision carries (row X6); INIM's own KeyPackages,
   Welcomes and group messages are decoded by an independent RFC 9420
   reader and checked against RFC 9420 and Marmot (row X7). Details in
   p3-binding.md §10.
7. **Own work superseded by branch selection** (added 2026-12-15): the
   engine decides, the node acts, as MDK's runtime does — own rows keep the
   transport id they went out under and are marked from the engine's record
   after a branch change; superseded own changes go through
   `reissue_superseded_own_commit`; a lost invite is re-issued with fresh
   KeyPackages over `KP_FETCH`; an invitee holding the lost invite's copy
   gets a rejoin offer, which replaces its copy only on the user's consent.
   Details in p3-binding.md §12.
8. **Transport refused by our own policy** (added 2026-12-16, owner
   decision; E-5 finding 5): when our router refuses a send to a member
   (I2CP `MessageStatus` 5 — its key left our F-4 allowlist, fork patch
   0021), or the core revokes it itself (`Node::set_access`, Phase 4
   `revoke_client`), nothing more goes out to that member:
   - application messages owed to it end for good, also those sent before
     the revocation and not yet acknowledged (`NotDelivered` when no member
     got the message);
   - commits (and owed Welcomes) wait: the target stays owed, unsent, and
     spends no attempts; `sync_window` still ends it. When the core allows
     the member again (`authorize`, a local event) the frozen bytes go out
     at once in send order;
   - when our policy refuses every other member of a group, a send fails at
     once with `AccessRevoked` and nothing is staged;
   - when the member revoked us instead, our datagrams are lost silently
     and we retry on the normal schedule until `sync_window`.
   **Warning shown on revocation** (with the shared groups, Phase 4): the
   revoked member stops at our first change in each shared group — it
   cannot apply anyone's later commits until ours reaches it, because MLS
   applies commits in order. Row V6.
9. **A rejoin offer follows its author's branch selection** (added
   2026-12-16, owner decision; results finding 9a): frame `OFFER_STATE`
   (type 11, ADR-003), body `{w: Welcome transport id, n: seq, s: 0 current
   | 1 withdrawn}` from the author, or `{w}` — the invitee's query. The
   author tracks the commit each of its Welcomes came from and sends the
   new state on every change (retried until `ACK`); the invitee keeps only a
   higher `n`, does not list or accept a withdrawn offer, and asks the author
   before consent; without an answer in 30 s the offer is shown as not
   confirmed and consent is not blocked. Details in p3-binding.md §12. Row V7.
10. **A halted copy is recovered by an admin** (added 2026-12-16; AC-T-17
   in the form the owner set on 2026-12-16, option (a): member recovery over
   the binding, as in MDK, with a deliberate `Unrecoverable` in the test). When a member's engine reaches `Unrecoverable`
   (material inside the rollback horizon is gone, so it cannot evaluate a
   fork; Marmot `group-state.md`), the group is `FORKED` on that device:
   the user is told (`GroupForked`), nothing is staged or sent for it
   (`group_forked`; the engine refuses too), nothing of it is applied, and
   the halt survives a restart. The device asks one admin of its frozen copy
   at a time, in the order of their account keys, over frame `RECOVERY`
   (type 12, ADR-003) inside the authenticated session — the handshake of
   MDK's `marmot-session` group recovery, which MDK carries in its account
   inbox (a NIP-59 private wrap): request `{g, r, x, k: 0, d}` with the
   SHA-256 of the copy's MLS signature key; the admin's engine binds the
   exact leaf on its settled branch (`group_recovery_source`) and answers
   with challenge `{…, k: 1, s}`; the device answers with grant
   `{…, k: 2, s, p, sig}` — a fresh KeyPackage signed with its old leaf key
   (`sign_group_recovery`, possible only for a halted copy); the admin's
   engine checks membership, authority, source and proof
   (`validate_member_recovery`) and stages one `RecoverMembers` commit
   (remove and add of that leaf; admin roles kept). It is confirmed on the
   first `DELIVERED` like any commit; then its Welcome is released and the
   halted engine installs it in place of the frozen copy (no consent: the
   copy is unusable, nothing usable is replaced; stored history stays).
   Bounds as in MDK: a request lives 10 min, sends after 5, 15, 30, 60,
   120 s, 32 sends per episode, then it parks until the user retries
   (`retry_recovery`); an admin stages no second recovery of a member of a
   group for 10 min. State is in memory: after a restart a halted copy
   starts a new request; a staged commit is a frozen fanout the engine
   resumes (H4). A request from a healthy copy, for another member's leaf,
   or to a non-admin, and a grant with a wrong proof are refused by the
   engines. Details in p3-binding.md §13. Rows V11, V12.
11. **"Delivered" means stored** (added 2026-12-24, Phase 5 patch 1; found
   by measuring: of 300 messages written to a contact that was away 100
   arrived and 300 were acknowledged as delivered,
   [p5-plan.md](../plans/p5-plan.md) §2). Until then DELIVERED said that the
   engine had returned, also of a message it could not read any more.
   - **The answer to a whole `EVENT`.** For an application message:
     DELIVERED — it is in the receiver's timeline; RECEIVED without a
     fragment list — held unopened, something is missing; **UNREADABLE**
     (level 2, new) — it will never be read as it was encrypted. For a
     commit or a proposal: DELIVERED once the engine took it in, RECEIVED
     while it is held unopened. The receiver sends the next answer by itself
     when a held message was opened or given up, and answers a frame that
     comes again, also after a restart, from its database. All levels carry
     the epoch diagnostic.
   - **H2** confirms a commit on DELIVERED **or on RECEIVED of the whole
     frame**: either way it is outside the device (before, a held commit was
     answered with DELIVERED). A fragment's RECEIVED still confirms nothing.
   - **What could not be read is encrypted again**, the same Marmot app
     event, in the present epoch, for the whole group (so that members keep
     the same convergence witnesses, ADR-022), `only_to_members` = those it
     was written for and the author; at most 5 times for a recipient, then
     it has failed there. It is done on UNREADABLE, when the recipient names
     an epoch more than 5 past the message's (unless the author lags as far
     behind it: then not before it caught up), and when it holds the message
     for 60 s on the author's own epoch and branch. This replaces "the core
     never re-encrypts" (spec §6.7) for this case only; every other retry
     sends the frozen bytes.
   - **Order window.** To one peer no message of a group leaves more than 64
     places ahead of the oldest one of this device the peer has not taken
     (the engine reads a message at most 99 places behind its sender's
     newest), and no commit takes the peer more than 5 epochs past an
     application message it has not got (one it holds unopened holds up no
     commit: the commit may be what it lacks). A frame the peer passed over 8
     times in a row, though heard, no longer holds up the others.
   - **An own message is stored before the engine gets it** and waits, in
     order and over restarts, while the engine cannot take it. The same app
     event submitted again is the same message.
   - The state of a message is kept **per recipient**, with a reason when it
     failed. A message sent on a branch that lost has failed where it was not
     stored before (`superseded`); if that branch is selected again, it goes
     again. Rows DL1 … DL21.
12. **The outbox** (added 2026-12-24, Phase 5 patch 2;
   [p5-plan.md](../plans/p5-plan.md) §5).
   - **Own changes wait their turn.** A member has one change of a group
     under way at a time (H2); a further one is stored (`changes`) and made
     when the one before it is confirmed, in the order the user wrote changes
     and messages. The fanout of its commit names it
     (`set_host_change("inim-change/<id>")`), and that of a commit drained
     from the engine's queue names the queue entry (`set_queued_intent`, as
     MDK's session does; without it the change was made twice after a
     restart). A commit with nobody to take it is confirmed at once: this
     device stands in as its only endpoint.
   - **Readers.** Every first encryption carries `only_to_members`: the
     members of the moment and those being invited by a change ahead of it,
     without those a change ahead of it removes, also when that change failed
     after the message was written (`not_removed`).
   - **A message is encrypted when it can leave**: not while every reachable
     member has 64 of the group outstanding.
   - **A silent peer** (4 attempts without any datagram from it) is *away*:
     one unit of its oldest frame and one of another frame, each in its turn,
     by the pace of item 5; after a day 6 times as far apart (1 h at most). A
     new frame makes it asked within 30 s of the last time (item 13: 8 s).
     Any datagram from it ends that: every frame is due, in send order, with
     its attempts begun anew. After a start every peer counts as away until it is heard.
   - **An attempt is noted when a unit leaves** (H1: before it does), not
     when it is queued: a target without one certainly has nothing, and a
     message withdrawn then is `gone`.
   - **"Not yet".** A frame the receiver can do nothing with yet (a group
     message ahead of its Welcome, a passing error of the engine,
     `ResourceRefused`) is answered `RECEIVED` with an **empty** fragment
     list: nothing is held, the sender tries again as before, and knows that
     the peer is there. Until now it got no answer (item 3).
   - **What the engine fails at** three times is answered by what its record
     says of it (UNREADABLE for a message it never read, which is then
     encrypted again). A Welcome it cannot join from is answered UNREADABLE:
     the inviter owes it no more, removes the member and invites it anew,
     once, by itself.
   - **A withdrawn message** goes to nobody any more. If a copy of it has left,
     every recipient that has not taken it gets another application message
     of this device from the same epoch: one on its way, or an empty one (kind
     30078, `d` = `inim.blank.v1`, the epoch as content) encrypted before the
     withdrawal. The witness quorum of branch selection counts, per epoch,
     who wrote in it (ADR-022), so members that hold different messages of
     one author and epoch still choose alike. When that epoch is over and no
     such message exists, the withdrawal is refused. A copy that never left
     is marked `Failed` in the engine's record: it is no witness for its
     author either.
   - **A branch that lost.** Application messages of it are encrypted again
     by item 11's rule 30 s later, behind the changes the engine makes again.
   - **New keys.** After 500 own messages in an epoch, or 30 days in it, a
     self-update. OpenMLS reads no message more than 1 000 places past the
     last one it read of a sender in an epoch.
   - Rows OB1 … OB25.
13. **The pace** (added 2026-12-25, Phase 5 patch 3, R-5;
   [p5-plan.md](../plans/p5-plan.md) §7). Nothing of it is seen on the wire
   but in when datagrams leave: an older node talks to a newer one as before.
   - **The wait for an answer** follows the round trip to that peer (RFC 6298:
     smoothed value `s`, spread `v`): `s + max(v, s/4)`, 1 s to 60 s, plus 0
     to 25 % by chance, doubled with every further attempt the peer says
     nothing after. While nothing is measured it is item 5's. A unit that left
     more than once is measured only when its answer comes sooner than any
     can and it had left again because its wait was over (it answers the unit
     before), or when a second answer comes: the frame was there twice, so it
     had not been lost, and two of the times it left are as far apart as the
     answers. If none are, nothing is measured.
   - **What was overtaken** goes again at once: a unit that left before one
     that was answered counts as lost after `max(s, last) + max(s/8, v)`
     (RFC 9002 §6.1.2); of a fragmented frame only that fragment.
   - **The window** is 12 units and grows to 64 while it is full and answered.
     It is halved at most once in a round trip, never below 12, and only if
     the round trip has more than doubled within one to two minutes: on I2P
     datagrams are lost without a queue being the reason.
   - **A peer that was there just now** and falls silent is asked at least
     every 15 s for 2.5 minutes (a tunnel that broke is replaced within one),
     then at least once a minute until an hour after it went (a device goes
     from one network to another, and no node learns that the way is back; a
     peer not heard since this node's start is asked as before);
     then item 12's rule for one that is away. All that are away together are
     asked no more often than one in 4 s by this. Something new asks 8 s after
     the last question, not 30 s (1 s for each peer that is away, up to 30 s).
   - **Giving up** (a `KP_FETCH`, a relay, a refusal of an enrollment, a
     `HELLO`, a frame that steps aside for those behind it) needs the number
     of attempts **and** the time they took at item 5's pace.
   - **`ACK`s are put together.** The first after 200 ms without one leaves at
     once; what is owed after that leaves in one `ACK` 200 ms after the last.
     It names the newest frame first, by which the round trip is measured, and
     while it has fewer than 16 entries it says again what was said
     `DELIVERED` in the last two minutes: a lost `ACK` costs no copy if
     another follows. Entries with different diagnostics (item 3) leave in
     `ACK`s of their own.
   - **What the way needs goes first.** The messages that replace a contact's
     client key or its address (`d` = `inim.transport.rotate.v1`,
     `inim.card.update.v1`) stand behind nothing: not in the queue of item
     12, not behind other frames, up to 16 places past the order window of
     item 11, and a peer that is away is asked with them. The peer may be
     unable to answer until it has them (found by the first expert, row RT6).
   - Rows PC1 … PC10, RT6.

**Found in Phase 3 and fixed in the binding (2026-12-15)**: without the
group wrap of item 1, a fork whose two commits were applied on opposite
sides of a partition could stay split after the heal, and app messages of
the winning branch could be lost: the binding passed raw MLS bytes, so the
engine's handling of messages from branches it has not adopted never ran.
Matrix row V4 (`crates/inim-mls/tests/partition_fork.rs`) covers it
(p3-results.md, finding 1).

## Original open list (Phase 0)

1. Frame mapping (spec §6.3): one `EVENT` frame per MLS message; frame
   header fields (group id, transport id, kind), and whether the transport id
   is sent or recomputed by the receiver (recomputing proves the bytes).
2. Size: Welcome ≈ 1.2 KB + 0.34 KB per member, commit 9.3 KB at 100
   members, a 10-byte message 352 B [M: E-0]. One I2CP payload (62 686 B)
   holds a Welcome up to ≈ 180 members; the practical datagram size comes
   from E-10. Fragmentation and reassembly limits for Welcomes and large
   commits; Datagram2 vs Datagram3 per frame kind (ADR-002).
   E-10 (stand mode `e10`, [results](../plans/e10-results.md)): the frame
   size is the Datagram2 payload that fits n\* tunnel messages, n\* from
   `e10-decision.py`; **frame size 6571 B** (n\* = 7; 6751 B as Datagram3), CI run of record 49229625256. A datagram that
   fits I2CP but not the garlic message is dropped silently by the
   sender's router (`MessageStatus` 4), and a bundled LeaseSet adds about
   760 B to the first datagram after a LeaseSet change [M: E-10].
3. ACK semantics per level (§8): transport ACK (frame received and handed to
   `ingest`) is what H2 confirms on; which ACK carries `(epoch, truncated
   epoch_authenticator)`.
4. KeyPackage transport (spec §6.4/§6.5): inside `ENROLL_REQ` and over
   established sessions; never published.
5. Retry and give-up policy per recipient (members offline for days): the
   fanout stays non-terminal; when a member leaves the group its targets of
   application messages are abandoned (the fanout API has target
   abandonment), and a commit's only at `sync_window` (item 5 of "Decided
   for Phase 3").
6. Conformance: byte-level vectors against the engine's conformance vectors
   (Phase 3), and the binding checklist of `transports/README.md`.

## Verification
E0-1…E0-6 ([e0-test-matrix.md](../plans/e0-test-matrix.md)); Phase 3 fault
tests over real frames.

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
   applies commits in order. Row V6. Since 2026-12-25 (item 14) it has them,
   and our messages, from any other member who reaches it; the warning holds
   where there is none, and says otherwise that revoking takes nobody out of
   a group.
9. **A rejoin offer follows its author's branch selection** (added
   2026-12-16, owner decision; results finding 9a): frame `OFFER_STATE`
   (type 11, ADR-003), body `{w: Welcome transport id, n: seq, s: 0 current
   | 1 withdrawn}` from the author, or `{w}` — the invitee's query. The
   author tracks the commit each of its Welcomes came from and sends the
   new state on every change (retried until `ACK`); the invitee keeps only a
   higher `n`, does not list or accept a withdrawn offer, and asks the author
   before consent; without an answer in 30 s the offer is shown as not
   confirmed and consent is not blocked. Details in p3-binding.md §12. Row V7.
   Since 2026-12-25: an offer that came before the change that removed the
   invitee from its copy is joined once the copy has that change, as a Welcome
   that comes after it always was; there is no copy left to consent about. The
   two travel in different lanes and through different members. A withdrawn one
   is left alone until its author says that it stands again. Rows
   `sy3_the_invitation_first`, `sy3_taken_back_meanwhile`.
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
     30078, `d` = `inim.blank.v1`; its content: item 14) encrypted before the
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
14. **Sync** (added 2026-12-25, Phase 5 patch 4; spec §6.8,
   [ADR-006](ADR-006-group-mesh-gossip.md), [p5-plan.md](../plans/p5-plan.md)
   §8). An `EVENT` of a group is good from whoever sends it: its id is that of
   its bytes, its wrap proves that a member made it, and MLS says which. So a
   member that lacks one takes it from any other.
   - **The group log.** In a group of three or more every member keeps each
     group `EVENT`, its own and those of others, as it went over the wire, with
     the epoch and the **state** it was made in: `SHA-256("INIM/epoch-diag/v1"
     ‖ exporter secret)[..8]`, the `x` of an `ACK`'s `d`. Two branches have the
     same epochs, not the same states. What it could not open it does not pass
     on: only an `EVENT` that opened is proven to be a member's.
   - **`SYNC_REQ` compares**: `{g, k: 0, f, e, d, b, h, a?}`: the group, the
     first epoch the asker can use anything of (5 below its own, and not
     before its copy began), its epoch and state; for each epoch from there a
     fingerprint of the ids it knows, `SHA-256("INIM/sync/v1" ‖ frame ids,
     sorted)[..8]`, or 16, by the first four bits of the id, for an epoch of
     more than 256; and up to 128 ids it holds unopened.
   - **`SYNC_RESP` lists** `{q, l, m, c?, e, d, n?}`: the ids of what the
     answerer can send of the epochs, or sixteenths, that differ, messages
     and changes apart, in the order it got them, at most 352 and one
     datagram (`m` = 2: there are more, after `c`); the answerer's epoch and
     state; and, if that is not the asker's, the states its copy went
     through, up to 64, one for each epoch until now.
   - **`SYNC_REQ` asks for them**: `{g, k: 1, w}`, up to 64 ids, answered by an
     `ACK`, and then the `EVENT`s come. They are taken epoch by epoch, the
     messages of an epoch before its changes, and a change waits while a
     message is lacking that could not be read any more behind it (5 epochs).
     Then the two compare again until nothing is lacking.
   - **A change waits until nothing older is lacking.** Whoever made the
     changes a member missed is often there and sends them all at once; whoever
     wrote the messages before them may be gone, and those come from others,
     later. Five changes on they could not be read. So a device lets in changes
     of at most 4 epochs past the last one up to which somebody who was further
     on said that nothing is lacking, or past the epoch of the oldest message
     that was named and is not there yet. The next change stays closed: to the
     engine it is a message it has no key for, which it keeps. The member who
     sent it is asked within a second, so that this costs one round trip for
     every five changes. Only somebody who is further on can tell. If
     nobody does, it is let in after 3 minutes without any progress. A member that lies can hold others up that long.
   - **Only what is asked for is sent.** Who sees in a question that the asker
     has something else asks in turn.
   - **Who may ask**: a member; and somebody who was one, for what was made
     before its removal took effect, so that it learns of it. Its answer has
     `r`, the first epoch without it, in place of `e`, `d`, `n`. Anybody else
     gets an `ACK` UNREADABLE, whatever the reason. **Who cannot tell says
     so** (added 2026-12-27): to a comparison, `RECEIVED` alone answers that
     this device is not in the group itself, not yet (its Welcome is still to
     come) or no more, or that it has not got as far as the epoch `f` in which
     the asker's copy began, so that the asker may have been added since. It
     counts for nothing; UNREADABLE says that the asker is no member as far as
     this device sees, and twice of it that this one takes it for removed. At
     most 60 questions of one peer are looked at in a minute. **What that
     gives away**: a former member who still knows the group's id, with a
     changed program, can tell of a contact whether it is in the group
     (UNREADABLE) or not (`RECEIVED`), also when it joined after the former
     member had left. Without the difference nobody added on another branch
     (`sy3_invited_on_the_wrong_side`) would hear the truth. Accepted; to be
     looked at again in the security review (Phase 11).
   - **When.** 1 to 2 minutes after something new came to the group, not more
     often than every 5 minutes, with others by turns: up to five all of them,
     of `n` more than that `3 + log2(n)`, 10 s apart, one only while something
     new keeps coming. After a start with the first member
     who is heard, 15 to 30 s later. With the sender of a message that stays
     unopened for 30 s. With a member whose `ACK` names a state this device is
     not in, after a minute. With one that could not be asked, when it is
     heard. And with one every day or two if nothing comes at all.
   - **How long it is kept**: messages 14 days and 5 000 of a group, changes 90
     days and 1 000, 64 MiB of a group in all. The id stays known as long as
     its epoch counts in a comparison: whoever forgot it sooner than the
     others would ask for it again, and they for theirs, for ever.
   - **A withdrawn message** (item 12) is not passed on. The empty message
     names it by its transport ids (hex, a line each) in place of the epoch,
     and is sent whenever somebody has the message and somebody else may not.
     Whoever has it from its author drops it from the log.
   - **Copies that do not come together.** Two members who lack nothing of
     each other's and are in different states compare the ways they came. Both
     more than 5 changes past the last state they shared (more than either
     goes back, ADR-022), or one that would have to go back behind the state
     its copy began with: a **split**. If the other could still come over and
     does not, only after it has had all of this one's for five minutes, or has
     not got it in half an hour (2026-12-28). On the same way, and nobody reached
     has the change that leads on, nor anybody who was away and came within a
     day: **behind**. Another says that the asker was removed, and what it can
     see does not convince its copy, twice and at least five minutes apart:
     **removed** by that one, and its messages to it have failed
     (`not_a_member`). The user is told (`GroupRift`). MDK lets nobody replace
     a usable copy without its user's consent; so an admin on the side that
     leads (the higher epoch, then the lower name) removes the other and
     invites it anew (`Node::bring_back`), its user takes the rejoin offer,
     and what it wrote since the two parted goes again (item 12). Until its
     user agrees the others list it as apart. They ask it again after 20 to 40
     minutes, and if that lasts, after an eighth to a quarter of that time, two
     days at most (2026-12-29): one that comes back compares with some of them
     and not with each, and in a quiet group the rest would not find out.
   - **Access is between two** (item 8). A member whom one other refuses still
     has the group's messages from the rest.
   - Rows SY1 … SY13.
15. **Read receipts** (added 2026-12-27, Phase 5 patch 5; spec §8.2,
   [p5-plan.md](../plans/p5-plan.md) §9). A message inside MLS, `d` =
   `inim.read.v1` (ADR-003), told **to the author alone**, in the conversation
   of the two, also about a message of a group. Whoever has no conversation
   with the author tells nothing.
   - **Off until the user says otherwise**, for everybody or for one contact;
     and mutual: what a contact tells is kept only while this device tells it
     too. What was read while it was off is not told later.
   - It names up to 256 messages, each by the first 8 bytes of its app event
     id. A name counts only if it is that of a message of this device that went
     to whoever says it, in the group it says; anything else is counted
     (`read_of_none`, `read_elsewhere`) and changes nothing.
   - **One on its way to a contact.** What is read before the contact has it
     goes with the next. A contact that is away has one waiting.
   - `READ` implies `DELIVERED`: when it comes before the `ACK` the message is
     not sent again.
   - Receipts are no events, are shown nowhere, and go after 56 days.
   - Rows RC1 … RC10.
16. **A lane that is not open, and another network** (added 2026-12-27, Phase 5
   patch 5). While the transport has not said that a Destination is up (E5,
   ADR-025) nothing is handed over for it: no attempt is counted, a message
   there is `queued`, and taken back it is gone. When it opens, what is due
   leaves. When the device has come into another network
   (`Node::network_changed`), the round trips measured and the attempts made are
   forgotten and everybody something waits for is asked at once; whoever has
   nothing waiting hears nothing. How long a peer has been away is not
   forgotten: one that has been away for more than a day is asked once at once
   and then as seldom as before (item 12). Rows HL5, HL6, PC13.
17. **What is broken is told** (added 2026-12-27, Phase 5 patch 5; AC-T-12,
   AC-T-28; plan §9 b).
   - **Another protocol.** A frame says its version before anything else, and
     one of another version is not looked at. What stays the same for ever is
     `HELLO`: of version 1, with the versions its sender speaks, and names in
     `fs` whose last character is `!` are features the sender cannot do without.
     Whoever sends a frame of another version gets this device's `HELLO`, once
     an hour. `ContactProtocol` names what the contact speaks, once, until a
     frame of it is understood again. Nothing is tried in another version. A
     payload inside MLS of a later version (card, key, offer) is told in the
     same way, and what was there before it stays in force.
   - **A damaged database.** Both are checked page by page (the page codes of
     SQLCipher) and as a whole (`quick_check`) before the node opens; an error
     of a database while it runs makes it look at both files, once in ten
     minutes at most. Damaged: the node does not open, or stops for good, and
     nothing leaves it any more (`NodeError::Damaged`). A full disk is no
     damage.
   - **One group whose state cannot be read** is `Damaged` and told once a
     start (`GroupDamaged`); the others go on. A Welcome for a new copy of it
     takes its place.
   - **One node on a profile**: `Node::open` holds a lock beside the engine's
     database (`profile_in_use`).
   - Rows PM1 … PM4, DS1 … DS6, CC1, CC2.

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

# ADR-006: Group mesh and gossip bounds

Status: accepted for catching up (2026-12-25, Phase 5 patch 4); the caps of a
mesh group stay a draft until Phase 8

## Context
Tier A mesh groups (spec §6.6): each member needs reachability to every other
member, solved inside MLS via transport.offer messages. Catch-up relies on
member-as-relay; it must be bounded to prevent amplification (§6.8).

## Decisions
1. **Nothing is pushed** (2026-12-25; it replaces "gossip fan-out bound: max
   re-sends per event per peer per window"). The author sends to everybody, as
   it always did. What somebody missed it takes from another member, and only
   what it asked for is sent (ADR-021 item 14). So no member can make others
   send to a third one; what one can make another send it, it has to
   acknowledge itself (64 frames a question, the frame layer's window for
   each peer).
2. **How much is asked**: after something new came, each member compares with
   all others if they are five or fewer, with `3 + log2(n)` of `n` if they are
   more, at most once in 5 minutes, with one only while something new
   keeps coming; with one every day or two in a silent group. A comparison is
   two datagrams of about 100 to 200 bytes when nothing is missing. Measured
   (row SY5): ten members, 360 texts in two hours, 5 % loss: 4 datagrams of
   sync for each text, a ninth of all bytes. 60 questions of one peer are
   looked at in a minute.
3. **Dedup** by the frame id, always; by fingerprints of the ids of an epoch, so
   that ids travel only where something differs.
4. **`sync_window`** (2026-12-25; it was 14 days or 5 000 events): messages 14
   days and 5 000 of each group; **changes 90 days** and 1 000, because whoever
   lacks one can read nothing after it, and their authors owe them without
   limit of time already (ADR-021 item 5); 64 MiB of each group. Not a setting
   yet.
5. **Only what a member could open itself is passed on**, and only to members,
   and to one that was removed what was made before that took effect.
6. Removing a member (MLS) never revokes transport; revoking transport never
   changes MLS membership (§7.9): a member whom one other refuses has the
   group's messages from the rest.

## Still to fix (Phase 8)
- Tier A default cap 32 members until E-6/E-11 give measured numbers;
  client-list slots budgeted against §7.5.
- `group_transport_policy`: auto | ask | never; default ask (humans), auto
  (agents, per profile).
- Whether a large group needs more: a member that lacks something learns of it
  one to two minutes after somebody else got something new, or half a minute
  after it got something it cannot open.

## Why not otherwise
- **Offers to every contact, per message** (Briar's
  [BSP](https://code.briarproject.org/briar/briar-spec/blob/master/protocols/BSP.md):
  `OFFER`, `REQUEST`, `MESSAGE`, `ACK`, with a state per message and contact):
  in a group where everybody reaches everybody each message would be offered
  n² times. BSP needs that, because its members often reach only one another;
  INIM's author sends to all.
- **Range-based set reconciliation**
  ([Meyer 2023](https://arxiv.org/abs/2212.13567), as in
  [Negentropy](https://github.com/hoytech/negentropy)): several rounds, which
  over I2P cost seconds each, and an order that all agree on; authors' clocks
  are not one. The epochs of MLS are: a comparison never goes further back
  than the five epochs a member can still read or go back to, so one round of
  fingerprints by epoch is enough, and sixteenths of an epoch where it holds
  many messages.
- **A list of all ids** (`have_ids`, spec §6.8): 80 KB for 5 000 messages at
  each comparison, though in most of them nothing is missing.

## Verification
Rows SY1 … SY12 of [p5-test-matrix.md](../plans/p5-test-matrix.md); in Phase 8
the caps and 32 members.

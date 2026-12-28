# ADR-010: File transfer

**Status: accepted (2026-12-28)** with spec v0.13 §6.9. Written by an independent expert as a draft (2026-12-22), checked and amended by L1.
The wire formats are frozen in ADR-003 with vectors, with the patch that uses them.

- **Builds on:** ADR-026 (streams), ADR-020 (no relay lists), Marmot
  `encrypted-media-v2` (`marmot` at `2f213a4`), MDK `v0.23.0`.

## Question

How do files and voice messages travel without a server, with Marmot's
encryption, and how do they resume?

## Decision

1. **Marmot's encryption, a key of our own per file.** A kind-9 chat event with
   `imeta` tags of the format `inim-media-v1`: the fields, the cipher, the nonce, the
   hashes and what is bound to the data as in `encrypted-media-v2`, with the
   version's name in the bound data. The key is 32 random bytes per file and travels
   in the offer, tag `["inim-key", <offer id>, <key>]`, inside MLS like a text. The
   format has a name of its own because under Marmot's name the key is found in
   another way.
2. **Locator `inim-stream-v1`**, value `inim://f/<offer id>`; whoever does not know it
   shows the message without the file.
3. **No group component `0x800b`.** Its policy needs at least one HTTP(S)
   endpoint, and it belongs to Marmot's format, which INIM does not send.
4. **The receiver fetches** ciphertext from an offset over a stream of type 1.
5. The sender keeps nonce, file key and tag with the offer and encrypts while
   reading the source; no second copy on the disk. The tag covers the whole
   ciphertext, so it is computed once when the offer is made.

## Alternatives

| Alternative | Why not |
|---|---|
| Marmot's key, from the media secret of the event's epoch, with the offer pinned to it (`expected_epoch`; this decision until review) | INIM's queue encrypts a message again in a later epoch: when its branch lost, when a receiver could not read it, when the user sends it again. L2 tried it on the node's simulator with three members, one of whom gets the offer after the group has changed. After 1, 3 or 5 changes the secret does not come with the event; after 8 the offer was encrypted anew, the secret comes and is **another one**: the file cannot be opened. The engine also refuses a pinned message while anything waits before it, so "written offline, sent later" would not work for files. And a stored secret of an epoch opens all files of that epoch, a key of a file one |
| Chunks as `EVENT` frames through the engine | Every chunk would go through MLS and the databases; no congestion control |
| Pushing the file | Traffic and disk use before the receiver agreed |
| A hash tree over blocks | Checks every block at once, and a damaged transfer would not have to start again; but it is new cryptography where Marmot has one, and QUIC already protects the bytes on the way |
| Blossom or any HTTP storage | Clearnet |

## Consequences and limits

- **Who may fetch is asked at every request**, not when the offer is made: the
  conversation still exists, the asker is a member now and not blocked. The node keeps a
  ready table of rights (contact → offers, services, rules) and replaces it with every
  change; the stream side looks there and never waits for the node, which may be busy
  in the engine. A revocation changes the table first and sends A11 after it.
- **`inim-key` never leaves the node** by the API, an event or a log.
- **`received` and `declined` go to the author alone**, in the 1:1 conversation.
- **Agents** (ADR-015 §14): an agent offers from the directories the owner
  named and fetches into one; the path is resolved once and opened relative to
  that directory (`openat2` with `RESOLVE_BENEATH`, `RESOLVE_NO_SYMLINKS` on
  Linux), so that a link made after the check leads nowhere.
- Sender and receiver must be online together. A hub or another member that
  holds the ciphertext can serve it later; the event already carries its hash.
- The whole ciphertext is needed before the first byte is released.
- A source that changed after the offer ends the offer.
- Files of more than one group: one offer per conversation, the content is not
  shared between them.

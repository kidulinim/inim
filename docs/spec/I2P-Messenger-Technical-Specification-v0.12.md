# Technical Specification
**Project:** INIM — I2P-native serverless P2P messenger for humans and agents (working name)
**Version:** 0.13 (supersedes v0.12; the file keeps its name, other documents link to it)
**Date:** 2026-12-28 (v0.13: streams, files, contact services, own devices, §0.10); v0.12 of 2026-12-13; E-0, E-3 and F-10 results and the E-10 gate decision added 2026-12-14; Phase 3 binding decisions (ADR-021) added 2026-12-14; retry order to a silent peer (§8.3), the group-message wrap (§6.3, §6.7) and own work superseded by branch selection (§6.7) added 2026-12-15; revocation order and E-5 results (§7.9 B, App. A F-4, App. C E-5) added 2026-12-15; INIM's MDK fork, the rejoin-offer state, a member refused by our own policy and the retirement of a regenerated message's queued intent (§6.3, §6.7, §7.9 B; AC-P3-D07) added 2026-12-16; recovery of a `FORKED` copy (§6.3, §6.7; AC-T-17) and the Marmot byte vectors (§15.1; AC-T-22) added 2026-12-16; the privacy reason of the re-resolution rule (§7.10) and the E-7 and E-9 results (App. C) added 2026-12-17; owner decisions of 2026-12-17 — enrollment Destinations and the public contact link (§6.5), lanes (§7.2, §7.5), one padding bucket (§7.5), App. E — added 2026-12-17; discovery by npub (§6.5, ADR-024) added 2026-12-17; discovery while the owner is offline (helpers, §6.5) added 2026-12-17; discovery by npub through a request box in place of both (§6.5, §13, §14.2, §15.1, §19, App. A F-13 … F-15) added 2026-12-23
**Status:** Implementation specification. Proceed phase by phase. Unresolved consequential behavior requires an ADR or verified upstream behavior. Nothing marked **[TV]** may be relied on before it is verified.

---

## 0. Conventions and changes from v0.4

### 0.1 Conventions

- MUST / SHOULD / MAY are normative.
- **[V]** = verified against a public upstream source on 2026-11-13 (sources in Appendix F). Re-verify against the pinned revision before implementing.
- **[TV]** = to verify (Phase 0/1) before relying on it. A coder MUST NOT treat a [TV] statement as fact.
- **[M]** = measured on the pinned fork or the pinned engine in a recorded experiment or test (report linked in the text). Supersedes [V]/[TV] for that statement.
- **[P]** = measured with a research prototype on a local stand (four fork routers on loopback, a lane's session options, added delay and loss) by the author of the draft v0.13 on 2026-12-22; the figures of §7.11 were measured again by L1 on 2026-12-28 with the router of the day ([e13-plan.md](../plans/e13-plan.md) §2). It explains a choice; it is not evidence for a criterion. E-13 repeats it on the CI stand and on the real network before anything relies on it.
- "Peer" = another INIM core instance, human-operated or agent-operated. The protocol does not distinguish them.

### 0.2 What changed in v0.5

| Area | Change | Reason |
|---|---|---|
| §6 (new) | **Marmot-over-I2P profile.** Defines how every role that Marmot assigns to Nostr relays (KeyPackage distribution, event ordering, Welcome delivery, epoch catch-up) is performed without relays. | Marmot was designed with relays as the delivery service; removing them leaves gaps v0.4 did not fill. |
| §6.5 / §7.3 | Address Bundle containing a private auth key is **replaced** by Contact Card + Invitation + two-way Enrollment. Permanent auth private keys never travel; bootstrap credentials are short-lived and rotated. | v0.4 exposed a long-lived private credential in a QR code and had no defined reply path. |
| §7 | i2pd is **our fork**. Fork requirements listed (Appendix A). Per-remote-destination client-auth key ring, runtime authorization updates, router-level peer allowlist, I2CP not reachable by other apps. | Stock `i2cp.leaseSetPrivKey` is one key per session, which cannot work with per-contact credentials. |
| §7.4 | **ADR-002 proposes datagram-first transport.** I2CP does not provide streaming; a non-Java I2CP client must implement the streaming library itself. | Discovered during review; changes the transport design. |
| §4 | `sqlx` dropped in favor of `rusqlite` + SQLCipher; MDK (Marmot Development Kit) adopted as the Marmot/MLS engine; single-owner core daemon. | OpenMLS storage is synchronous; atomic MLS+message transactions. |
| §7.7 | Transit tunnels are a user option (on/off, share percentage). | Owner requirement. |
| §10 | Agent interface is first-class: JSON-RPC, idempotent send, event cursors, approval queue, MCP promoted, prompt-injection rules. | Agents are intended users. |
| §13 | Phases reordered: experiments first; CLI/agent early; relay-less protocol before UI. | CLI is the e2e test harness. |
| §19 (new) | Relay readiness: member-as-relay now, I2P-hosted relays later. | Owner requirement. |

### 0.3 What changed in v0.6

| Area | Change | Reason |
|---|---|---|
| §6.6 | **Group tiers:** A (mesh, small), B (hub-hosted MLS, thousands), C (community mode, tens of thousands and more). Replaces the single "≤ 32" mesh limit. | Owner requirement: very large or unlimited groups. A relay-less mesh cannot reach that size; reference products cap MLS groups at ~100. |
| §6.1 | Bridges to Nostr/WhiteNoise removed from scope entirely. | Owner decision: all such paths are clearnet. |
| §7.7 | Desktop/headless transit default share set to 50 %. | Owner decision. |
| §10.1 | Android distribution via GitHub releases; no Google dependency; app never self-updates over the clearnet. | Owner decision. |
| §19, App. C/D | Hub role for relays; experiments E-11/E-12; ADR-016. | Supports tiers B and C. |

### 0.4 What changed in v0.7

| Area | Change | Reason |
|---|---|---|
| §6.6 Tier C | ADR-016 policy: **follow upstream first.** Adopt whatever Marmot/WhiteNoise specify for very large groups; choose between the candidate designs only if upstream has nothing by Phase 12. | Owner decision: do not invent large-group security design. |
| §10.1 | Release-key custody rules; optional wake-up service hosted inside I2P (ADR-017). | Owner questions on key storage and notifications. |
| §19 | Volunteer hubs expected; metadata exposure and per-group hub choice documented. | Owner expectation. |

### 0.5 What changed in v0.8

| Area | Change | Reason |
|---|---|---|
| §10.1 | The optional wake-up service inside I2P is **on by default**; the user picks the host or turns it off. | Owner decision: the user decides, not a hard-coded default of "off". |
| §10.1 | Release keys are generated on the owner's own machine, with an encrypted backup copy on the owner's server. A helper script (`gen-release-keys.sh`) is part of the repository tooling. | Owner decision; keys must never be created in an assistant session or shared environment. |

### 0.6 What changed in v0.9 (after review of the first Phase 1 commits)

| Area | Change | Reason |
|---|---|---|
| App. A F-1 | Key ring is keyed by the **blinded-key identity** (`SHA256(sigtype ‖ signing pubkey)` of the remote Destination, i.e. what a b33 address carries), **not** by the daily-rotating store hash. | In i2pd the store hash seen in a lookup rotates every day; a ring keyed by it never matches. |
| App. A F-11 (new) | I2CP lookup of a **blinded (b33) destination** that runs the encrypted-LeaseSet request with the key ring and returns the resolved Destination to the session. | i2pd 2.61.0 I2CP resolves only by hash/address-book name (`I2CP.cpp` "TODO: handle blinded addresses"); `SendMsgTo` uses `FindLeaseSet(ident)` only. Without F-11 a session cannot reach a Secret Destination at all. |
| App. A F-2/F-3 | Scope clarified: over I2CP the **client builds and signs the Encrypted LeaseSet itself** (i2pd accepts a client-supplied type-5 LS and wraps it). Per-client auth lists and padding are therefore generated by the core (Rust, ADR-018), not by i2pd. F-2/F-3 apply only to the embedded `ClientDestination` path. Decision between the two paths: ADR-008/ADR-018 after E-1. | `ClientDestination` builds encrypted LS from `m_AuthKeys`; `I2CPDestination` does not. |
| App. A F-4 | Allowlist is keyed by the contact's **ECIES-X25519 static public key(s)**, enforced inside the New Session handler right after the sender static key is known and **before** any clove/payload is handed to the application. Zero static key (anonymous NS) = dropped by default. Revocation also closes existing sessions and tag sets. | The remote Destination is not known to the router before payload processing; a gate after `HandleNextMessage` returns is too late. |
| §6.5 ContactCard | ContactCard and Enrollment carry the contact's **ECIES static public key(s)** (all enc types the profile uses) in addition to `dest_b33`. | Required by F-4. |
| App. A F-5/F-8 | Events and allowlist/policy commands use a **separate control channel** (Unix socket / in-process pipe), length-prefixed **CBOR** commands and events, versioned, access by filesystem permission or token. I2CP remains data plane only. | Avoid ad-hoc I2CP extension types; one schema for events. |
| App. A F-9 | Datagram2/3 over **I2CP** remains **[TV]**: handlers exist inside i2pd's `DatagramDestination` but `I2CP.cpp` has no protocol-type handling. | Phase 0 note was ambiguous. |
| Process | Patch series must be a real incremental series (`git format-patch`), CI applies it sequentially on the clean pinned base (2.61.0 until 2026-12-24, then i2pd-hardened, now 3.0.0.1-hardened3) and builds; a patch is "done" only when its behaviour is implemented, built and covered by a test. | First commits had identical 0002/0003 files, header-only declarations. |

### 0.7 What changed in v0.10 (after review of F-1, F-11 and ADR-019)

| Area | Change | Reason |
|---|---|---|
| F-1 / ADR-019 | The INIM fork has **no legacy shared-key mode**: `i2cp.leaseSetPrivKey` is rejected, and a missing key-ring entry always means "decrypt without a key". Mode is never inferred from the ring being empty. The core must also **require auth type DH** on every remote LeaseSet it accepts; an Encrypted LeaseSet without per-client auth decrypts with an empty key and is not private. | Revoking the last contact would silently re-enable a shared key; fail-closed only holds for LeaseSets that use client auth. |
| F-1 | `RemoveKeyRingKey` also evicts the cached remote LeaseSet (stored under both its ident and its store hash) and the routing session for that peer. | The cache bypasses the key ring; after key removal `SendMsgTo` kept working until expiry. |
| F-11 | The blinded branch uses only the session's own destination and key ring; no fallback to the router's shared local destination. A decryption failure completes the request immediately with a null reply; the timeout applies only when no floodfill answers. | Wrong destination ring; inaccurate documentation. |
| §7.10 core contract | The core **re-resolves b33 through HostLookup** before sending when the cached LeaseSet is missing or expired, on `NoLeaseSet`, and after the daily blinded-key rotation. Over I2CP a plain by-hash request cannot fetch an Encrypted LeaseSet. | `I2CPDestination::SendMsgTo` falls back to `RequestDestination(ident)` by real ident hash. |
| F-4 | A static-key match is a **pre-filter, not authentication**: the sender proves it holds the static key only when the payload AEAD succeeds. "Accepted" is valid only after successful payload decryption; "dropped" gives the sender no response and no oracle. Drop counters are rate-limited with no per-packet log line. A contact's card holds a **set** of static keys; revocation removes the whole set; key rotation by a peer is a new card version. | Prevents a design that treats claimed keys as identity. |
| E-1 | Cases added: key removed → cached LeaseSet evicted and not resolvable; expired LeaseSet → core re-resolves via HostLookup; LeaseSet without per-client auth → core rejects it. Because the key ring is unreachable before F-8, E-1 uses a **test-only key-ring preload file** read at router start (not shipped). | E-1 must run before F-4 is stacked on unverified patches. |
| Process | CI fetches the upstream tarball with a pinned SHA-256 (or a pinned commit), not by tag only; `build.log` contains compiler version, stderr and applied patch ids; "compiles clean" requires a green CI run on that commit. | Evidence for build claims. |

### 0.8 What changed in v0.11 (after E-1 cases 4/5)

| Area | Change | Reason |
|---|---|---|
| §6.5 ContactCard, §9.3 | `ecies_static_pub[]` is defined precisely: the X25519 key(s) of the **LeaseSet encryption-key section** of the profile's Destination, i.e. the remote static key of ECIES-X25519 ratchet sessions, not the identity's crypto key. The core generates, stores (encrypted, backed up) and keeps these keys stable and hands them to the router in CreateLeaseSet2; it never relies on the router's own temporary-key file. Rotation is a new card version. | A stock i2pd destination uses a random temporary LeaseSet key (`destinations/<b32>.<type>.dat`), regenerated after a data reset; a card listing any other key cannot be used to close sessions. |
| §7.6 | Before sending to a contact, the core checks that the resolved LeaseSet's encryption key(s) are in the contact's `ecies_static_pub[]`; on mismatch it **fails closed** (`peer_key_mismatch`) and asks for a new card version. | Every ratchet session is then keyed by a key the core knows, which revocation relies on. |
| §7.9 B.3, App. A F-1 | Each key-ring entry carries the contact's static key set (registered over F-8 together with the client-auth key); removing the entry closes the sessions and tag sets keyed by that set. The v0.10 "routing session eviction" depends on it. | Measured in E-1 case 4: with the key known, the established session is closed (session count 1→0) and the next send fails with `NoLeaseSet`; without it, the next message is **still delivered** after the key-ring entry was removed (cache eviction alone does not stop an established session). |
| App. C E-1, §15.1 | "Key removed" is tested on an **established two-way session**. One-way traffic never establishes an ECIES-X25519 session (i2pd registers an outbound session only after the peer's NewSessionReply) and therefore cannot test session closing. | E-1: the first case-4 runs revoked nothing (`0→0`) because no session existed. |
| Process | A criterion that is the **absence** of a log line or event is valid only together with positive evidence that the checked code path ran (a counter, a byte-identical file, a marker line). Test fixtures that a test plants (keys, files) are verified positively as used. | E-1: an absence check passed vacuously because it searched for the wrong identifier, and a planted key was silently never used. |

### 0.9 What changed in v0.12 (owner decisions of 2026-12-13; Phase 1 results)

| Area | Change | Reason |
|---|---|---|
| §4, §5.2, §6, App. D ADR-001 | **Marmot/MLS engine: the current MDK engine** (`cgka-engine`, `cgka-traits`, `storage-sqlite`) pinned by **git tag and commit** (`v0.23.0` at this revision), replacing `mdk-core` 0.8. Protocol: the **Marmot specification (v2)** at the commit the pinned MDK tag implements, replacing "MIP-00..03". | Upstream replaced `mdk-core` and the MIP files on 2026-07-02; `mdk-core` 0.8.0 is a closed line with open OpenMLS advisories (GHSA-rrmv-c79f-cf5r, GHSA-w62v-gv48-63rh). The new engine has built-in commit convergence, pluggable transport and atomic storage. ([p0-pins.md](../plans/p0-pins.md)) |
| §6.1, §6.3, App. D ADR-021 | INIM defines a **Marmot transport binding for I2P** (the extension point Marmot v2 defines for transports); Nostr relay transport is never used. | Marmot v2 separates transport bindings from the protocol (`transports/README.md`). |
| §6.7, ADR-004 | **Commit ordering by the engine's convergence** (publish-before-apply, canonical branch selection); INIM's own CR-1…CR-4 rules are withdrawn and replaced by verification requirements. | The engine implements what §6.7 was missing; E-0 and Phase 3 verify it over INIM's transport. |
| §5.4 (new), §6.5, §10, §11, §15 | **Profiles**: self-declared name/about as a signed Nostr kind-0 event, exchanged only inside established MLS conversations; local petnames; never fetched or published. | Owner request; no relays, no clearnet. |
| §6.6, §19, ADR-020 | Relays and hubs are **I2P services**; their addresses travel in an I2P routing app component (id in the application-owned range ≥ `0xF000`, which the protocol never assigns), never in Nostr relay fields. INIM objects carry no relay list. | Marmot v2 makes Nostr routing (`0x8004`) optional; large groups need hubs (Phase 12). |
| §9, ADR-007 | **Store of record split**: the engine's SQLCipher database holds MLS state and messages; the INIM database holds identity, contacts, transport and delivery state, keyed by Marmot message id. | `mdk-sqlite-storage` 0.8 could not share a transaction; the new storage is atomic per processed message (ADR-007 option D, owner decision). |
| §4, ADR-003 | Deterministic CBOR profile **accepted** for every INIM-own structure (owner). | Already used by the fork control channel (F-8) and the core. |
| §4 | Toolchain: the pinned MDK tag's Rust version (1.97.1 at `v0.23.0`); `rusqlite` line follows the engine (0.41). | One libsqlite3-sys per build. |
| App. A F-2/F-3/F-12, §7.9, §7.10, App. B | ADR-018 Option A written in: the core builds the Encrypted LeaseSet over I2CP; the fork verifies and publishes it (F-12); confirmation = F-5 `leaseset_verified`. | ADR-018 accepted 2026-12-07; CI-verified. |
| §6.5 step 3, App. C E-4 | [TV] closed: the server can reply by identity from the client's LeaseSet bundled in its own messages, until that LeaseSet expires. Enrollment under the F-4 allowlist needs a rule (decided 2026-12-17: enrollment Destinations, ADR-005). | E-4 [M]. |
| §7.5, App. C E-6 | Capacity **T ≤ 82** (client entries + self entry + leases) per Encrypted LeaseSet; padding of the total in buckets (F-3, core). | E-6 [M]. |
| §7.4, App. A F-9 | Datagram2/3 over I2CP present; router-side sender check `inim.requireDatagramSender`; largest I2CP payload 62 686 bytes. | F-9 [M]. |
| §7.7 | On Android transit is switched on by hand only; the conditions pause it; a router is hidden (F-14) or relays (2026-12-25). | Owner decision. |
| App. A F-14 | No caps flag `H`; new identity at every start; which routers it connects to (2026-12-25). | F-14 design. |
| §7.7 | Transit mapping to `notransit` / `share` / `limits.transittunnels` verified; runtime change through the control channel (F-6). | F-6 [M]. |
| App. A F-10 | "Android JNI library target" reads as a native library with a C API called by the core; no JNI bindings. | F-10 design (ADR-008). |
| §6.7, §8.4, ADR-007, ADR-021 | **E-0 (2026-12-14):** the engine runs over an INIM transport stand-in with no Nostr crate; the host contract H1–H5 (freeze before send, confirm on the first ACK, ACK after ingest, restart, scheduler duties) is now normative. The rule "published = every reachable member accepted" is replaced by "first recipient ACK". | E-0 [M]; the old rule blocks a sender's own commit until every member is online. |
| §6.6, §6.3 | Welcome ≈ 1.2 KB + 0.34 KB per member [M: E-0]: one I2CP payload (62 686 B) holds a Welcome up to about 180 members; larger groups need fragmented Welcome delivery. | E-0 [M]. |
| §13 Phase 1, App. C E-10, App. E | **E-10 belongs to the Phase 1 exit gate** (owner, 2026-12-14). | ADR-021 needs the frame size before Phase 3. |
| §9.1 | The engine enables SQLCipher memory security (process-wide; covers the INIM database too): new engine database ≈ 1.6 s, reopen ≈ 60 ms on the reference machine; best effort on Android (mlock budget). | E-0 [M]; MDK default kept. |
| §4 | Marmot specification snapshot `487afcd1` (last spec commit before the MDK tag); one `nostr` revision (the MDK tag's) in the build. | E-0. |
| §7.4, App. C E-3, App. D | **ADR-002 decided: A, datagram-first** — Datagram3 with the router's sender check, Datagram2 for the retry; frame-layer requirements measured (one unit then wait for its `ACK` to a peer without a session, a retry timer on every unit, 8 × 4 KiB window). | E-3 [M], CI run 49144302859. |
| App. A F-10 | Embedded router (fork patch `0019`, C API) and Android library `libinim_i2pd.so`, reproducible. | F-10 [M], CI run 49121345409. |
| §6.5, §7.2, §7.5, §7.10, §13, §14.2, §15.1, App. E, ADR-005, ADR-023 | Owner decisions of 2026-12-17: enrollment through a separate **enrollment Destination** (lanes keep a strict allowlist); a **public contact link** (multi-use, revocable, off by default; request queue, blocklist by npub); **lanes** — further Destinations of a profile when one LeaseSet (78 peers) is full; LeaseSet padding to **one bucket, T = 82**. | App. E items 3 and 4; owner request: open contact for those who want it, no limit on contacts. |
| §6.5, §13, §14.2, §15.1, App. E, ADR-024 | **Discovery by npub** (owner, 2026-12-17): an npub alone leads to its owner's discovery link through four npub-derived slots carrying an npub-signed record; cannot be forged or read, can be blocked by an attacker who targets one npub (mitigated, measured in Phase 4). First start asks, "yes" preselected; agents and headless off by default; switchable. While the owner is offline, helpers among the owner's contacts publish records signed in advance for 365 days. | Owner: "an ordinary person needs nothing but an npub"; helpers' horizon one year (owner). |
| §6.5, §13, §14.2, §15.1, §19, App. A F-13 … F-15, ADR-024 (second edition) | **Discovery by npub is a request box** (owner, 2026-12-22): nobody publishes anything about itself; whoever looks for a person leaves a sealed, signed one-time invitation in slots of I2P's network database that follow from the person's npub, a week ahead; the person reads the own box. A request lives 30 days by default, up to a year by choice. Replaces the discovery record and link and the helpers of the row above. A hub that keeps a box for a seeker who is away comes with stage 12. | The first form told everyone who knows an npub when its owner is online (fact 5 of ADR-024); two experts, floodfill rules measured on the code of i2pd and Java I2P. |
| §7.10, App. C E-7, E-9 | The re-resolution rule's privacy reason: a send by identity without a cached LeaseSet makes the router look up the contact's plain identity hash at the floodfills. E-7: no key regeneration across core and router restarts and a router data reset; E-9: the router originates only router links and reseed, interop with stock i2pd. | E-7, E-9 [M], CI run 49882418809. |
| §5.4, §6.5, App. E, ADR-005 | Owner decisions of 2026-12-18: a contact request carries an optional unverified **name** (≤ 64 characters) and **note** (≤ 256), signed with it; one **text rule** for names and notes (and the profile fields). Contact objects' wire formats frozen (ADR-005): cards and invitations name a Destination in compact form (the b33 alone does not give its hash), KeyPackages in `ENROLL_REQ` as TLS bytes. | Owner: a stranger's request is decided with a name and a note; WP4 patch A. |
| §7.10, §7.9 B, §9.1, App. D, ADR-025 | The async `I2pTransport` trait is replaced, as the shape of the boundary, by **sans-IO actions and events** (ADR-025): the core creates and stores every Destination key, client list, allowlist and credential; the transport holds them in memory and applies them as desired state. | Agreed by the WP3 and WP4 authors, 2026-12-18. |

### 0.10 What changed in v0.13 (2026-12-28)

Owner request: besides messages, contacts exchange files, open each other's services (ssh among them), forward ports and use their own devices, with the anonymity of the messages kept and no clearnet anywhere, not even as a fallback; and an independent agent can do all of it as a person can. Written by an independent expert as a draft on 2026-12-22 (base `58daecf`), checked and brought to the present state by L1. The MVP (§2.2, §15.3) does not need it.

| Area | Change | Reason |
|---|---|---|
| §7.11 (new), §3, §4, §7.4, ADR-026 | **Stream plane**: QUIC streams inside the Datagram3 units of the lane a contact is placed in, I2CP port 1, no new Destination, no router change for it. | Files and services need ordered, flow-controlled streams and congestion control, which the frame layer does not have (§7.4 names it as the risk of variant A). |
| §6.9, ADR-010 | **Files and voice messages** written out: Marmot's encryption with a random key per file that travels in the offer, an INIM locator, fetched by the receiver over a stream, resumable. The [TV] on reuse is closed. | Owner request; Phase 9. |
| §6.12 (new), §10.7 (new), ADR-027 | **Contact services**: a contact opens a web page, a folder, a TCP service or a program I offered to them, by name; default deny, per contact and per service; web pages only in a browser the operating system keeps off the network. | A page can carry a visitor's request past the tunnel; settings of a normal browser do not stop it [P]. |
| §6.13 (new) | **Own devices** as separate profiles marked "mine"; clipboard. | No shared key between devices; real multi-device stays Phase 13+. |
| §6.14 (new), ADR-028 | **Terminal, remote command, copying and synchronizing: ssh through `inim pipe`**, for people and agents alike. INIM has no terminal of its own. | The most dangerous function is not written anew when a proven one runs through the pipe. |
| §7.6, §7.9, §7.10, §9.1, §9.3 | Port rule for inbound units, revocation covers streams, two actions and one event more (ADR-025: A10, A11, E12), tables and keys. | Consequences of §7.11. |
| §10.2, §10.3, §10.5, §11, ADR-015 | Commands, API methods, agent capabilities `files.send`, `files.receive`, `services.open`, `services.grant`, `services.offer`, off by default. The owner sets the bounds once (which contacts, ports, directories); within them an agent works without anybody. | An independent agent offers and uses services by itself; a message that talks it into something gets no further than its bounds. |
| §14.2, §14.3 | Two threats added that exist today, without streams: **online schedule** and **load pattern**; threats of pages, services and files. | Recent work locates I2P services by their schedule (App. F). |
| §13, §15.1, App. C, App. D, App. E | Phase 9 extended, Phase 9b, tests, experiments E-13 and E-14, ADR-010, 026, 027, 028. | |
| App. A F-10 | The I2CP server's thread stops before its sessions are closed (patch `0041`). | A client that left at the moment of the stop ended a router of its own with a crash and left an embedded one running in part. |
| App. A F-15, App. B | A key of its own for every New Session Reply and two smaller faults (patches `0038`–`0040`); `crypto.ratchet.inboundTags` for lanes. | Found while streams were measured; they concern messages already. |

---

## 1. Goal

Build a privacy-focused messenger, Android first, with:

- End-to-end encryption using the Marmot protocol (MLS) used by WhiteNoise, implemented through the MDK engine on OpenMLS.
- Nostr-compatible identity (secp256k1 `nsec` / `npub`) as address book entry, login and signing key. Importing an existing Nostr key is a **deliberate feature**: any human or agent holding a Nostr private key can open an account and communicate while hiding their network location behind I2P. Nostr is used for identity, signatures and data formats only — never Nostr relays or any clearnet service.
- All messenger traffic exclusively through I2P, over Secret (encrypted) LeaseSets with per-client authorization.
- Operation with **no relays and no servers of any kind**. Optional I2P-hosted relays later (§19).
- Direct peer-to-peer delivery with a durable sender outbox.
- Equal access for humans (Android UI) and programs (CLI, Agent API, MCP) on one Rust core.
- Replaceable I2P router: our i2pd fork now, a pure-Rust router later, behind one transport contract.

**Layering (unchanged principle):** I2P protects the network path and restricts who may connect. MLS protects content and group membership. Neither replaces the other. The implementation MUST preserve both.

**Protocol reuse rule:** Reuse the Marmot specification (pinned commit) — identity, credentials, account identity proofs, KeyPackages, Welcome, app components, commit/epoch handling and convergence, message encryption — **as produced by the pinned MDK engine**, unmodified. Do not invent group cryptography, credential formats, or key mechanisms. Anything INIM adds (§5.4, §6.2–6.6) consists of a Marmot transport binding for I2P (the extension point Marmot defines for transports), signatures made with existing keys over domain-separated bytes, and MLS-protected application messages; it adds no new primitives. Adaptations require an ADR.

**Scope of "no clearnet":** The rule applies to the messaging layer and to every application component: no clearnet messaging, push, STUN/TURN, relay, update check, analytics, or fallback. The same holds for streams, files and services (§6.9, §6.12, §7.11): no direct connection between peers, no LAN discovery, no Bluetooth, no exit to the internet through a contact, and no way for an opened page to reach anything but the service it belongs to. The I2P router's own link layer (NTCP2/SSU2 between routers) and first-run reseed necessarily use the underlying internet; this is documented to users, and an offline reseed path MUST be provided (§7.8). The application never fetches updates over the clearnet: releases are distributed as signed artifacts through GitHub (manual download) and, later, over I2P (§10.1).

---

## 2. Scope

### 2.1 Product scope

1:1 and private group messaging; files; voice messages; services offered to contacts (web pages, folders, TCP); own devices (files, clipboard); real-time voice/video (subject to feasibility); public groups with discovery (later); Android UI; CLI; Agent API; MCP; I2P-only transport; no mandatory server.

### 2.2 MVP

| Feature | MVP | Notes |
|---|---|---|
| 1:1 text | Required | Core path |
| Contact enrollment (invite → enroll → MLS 1:1) | Required | §6.5 |
| CLI + Agent API (text, contacts, invites, events) | Required | Test harness and first-class user |
| Private groups (text) | Immediately after 1:1 is stable | Needs §6.6–6.8 |
| Android UI | Required | After CLI/Agent are working |
| Streams, files, voice messages | Deferred (Phase 9) | §7.11, §6.9; E-13 can run now |
| Contact services, port forwarding, ssh | Deferred (Phase 9b) | §6.12, §6.14, §10.7 |
| Own devices, clipboard | Deferred (Phase 9) | §6.13 |
| Real-time calls | Deferred, experiment-gated | §6.10 |
| Public groups, multi-device, I2P relays | Deferred | Must not be precluded |
| Clearnet or public servers | Never | No fallback |

### 2.3 Coder instructions

- "Deferred" means not implemented yet, not cancelled. Reserve frame types, API methods and storage columns.
- Do not invent cryptography where Marmot/MLS defines it. Do not claim a security property because an option is set; prove it by integration test against the pinned i2pd fork.
- When a consequential behavior is undefined, write an ADR; do not choose silently.

---

## 3. Architecture

```text
┌───────────────────────────────────────────────────────────────┐
│ Frontends: Android (Compose) │ inim-cli │ Agent API │ MCP     │
└──────────────────────────────┬────────────────────────────────┘
                               │ UniFFI (Android, in-process)
                               │ local IPC: Unix socket / named pipe + token (desktop/headless)
┌──────────────────────────────▼────────────────────────────────┐
│ INIM core (Rust) — single owner of a profile                  │
│  identity · marmot (MDK cgka-engine) · storage (SQLCipher ×2) │
│  protocol (frames, outbox/inbox, ACK, sync) · enrollment      │
│  group-mesh · permissions/approvals · api                     │
│  transport: I2pTransport  ── inim-i2cp client crate           │
│    port 0 frames │ port 1 stream packets (inim-stream, QUIC)  │
│  services: grants, gateways, file fetch (inim-services)       │
└──────────────────────────────┬────────────────────────────────┘
                               │ I2CP — Unix socket or in-process pipe (never open TCP on shared hosts)
┌──────────────────────────────▼────────────────────────────────┐
│ i2pd fork (embedded library on Android; child process on      │
│ desktop/headless): persistent Destination, Encrypted          │
│ LeaseSet, per-client auth, key ring, allowlist, tunnels       │
└───────────────────────────────────────────────────────────────┘
```

**Hard rules**

- Frontends never talk to i2pd. Only the core does.
- Only the core modifies identity, MLS state, transport keys, authorization lists, messages and permissions.
- All connectivity uses Secret LeaseSets with per-client authorization. No ordinary public LeaseSet, no clearnet fallback.
- **One core process owns a profile** (desktop/headless: daemon `inimd`; Android: the app's core service). CLI, agents, MCP and other UIs are clients of that owner over authenticated local IPC. They do not open the database themselves. This replaces v0.4's multi-process locking approach.
- The router is configured with nothing but INIM's own Destination: no HTTP/SOCKS proxies, no SAM/BOB, no `tunnels.conf` client/server tunnels, no address-book subscriptions, no web console exposed beyond a local diagnostic socket (Appendix A, F-7).
- Stream data never passes the thread that owns the databases. `inim-node` decides who may use streams and with which keys (§7.10); the bytes go from the lane's task to `inim-stream` and from there to `inim-services`. Frames leave a lane before stream packets.
- INIM opens a local listener only for the user's own explicit command (`inim forward`, §6.12). Everything else uses standard input and output or a Unix socket.

---

## 4. Technology stack

| Layer | Decision | Notes |
|---|---|---|
| Language | Rust 2024 | Toolchain = the Rust version of the pinned MDK tag (1.97.1 at `v0.23.0`). INIM crates that do not link MDK keep MSRV 1.90 [M: `build-core` msrv job] |
| Marmot/MLS engine | **MDK engine**: `cgka-engine` (OpenMLS group state machine and commit convergence), `cgka-traits`, `storage-sqlite` from `github.com/marmot-protocol/mdk`, pinned by **git tag + commit** (`v0.23.0`, `64d29df9`, at this revision) | MIT [V]. Not published on crates.io; releases are git tags with an upgrade guide each. INIM links only these crates — never `transport-nostr*`, `nostr-directory`, `marmot-session`, `marmot-app`, `marmot-observability`. **Do not copy code from whitenoise-rs (AGPL-3.0) [V].** |
| OpenMLS | the revision the pinned MDK tag pins (git `d8f4c85c` = 0.10.0-rc.1 at `v0.23.0`) | Never chosen independently of the MDK tag |
| Protocol revision | **Marmot specification (v2)**, read at commit `487afcd1a8e32a7a256a3f701fba23275f381f5f` (`marmot-protocol/marmot`, the last spec commit before the MDK tag; MDK does not state which spec commit a tag implements, so this is a reading base, not a conformance claim) [M: E-0] | "Adopted" docs; diff on every upgrade |
| Ciphersuite | `MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519` (0x0001) | The required Marmot suite [V]. Post-quantum suites only after an ADR |
| Identity | secp256k1, NIP-19 bech32 `nsec`/`npub`, BIP-340 Schnorr | §5 |
| Nostr | Keys, NIP-19, NIP-01 event format and signatures (Marmot account proofs, profile kind 0, Marmot objects where the binding uses them), NIP-44/NIP-59 where the engine needs them | **No relays, no directory, no clearnet** |
| Async | `tokio` in the daemon only | The core library and the engine are synchronous; database work runs on blocking threads |
| Storage | **`rusqlite` with SQLCipher**, the line the MDK tag uses (0.41 at `v0.23.0`) | Two SQLCipher databases per profile: the engine's (`storage-sqlite`) and INIM's (§9.1, ADR-007) |
| Bindings | `uniffi` → Kotlin | |
| Android UI | Kotlin + Jetpack Compose, Material 3, minSdk 26 | |
| I2P router | **INIM i2pd fork**, base pinned (BSD-3-Clause) | Appendix A |
| I2P control | **I2CP** via our `inim-i2cp` Rust client crate + the INIM control channel (F-8) | SAM not used |
| I2P data plane | Datagram3 with the router's sender check; Datagram2 for the retry; I2P's own streaming protocol is not used | ADR-002 decided (E-3 [M]), §7.4 |
| Streams | QUIC v1 (RFC 9000) through `quinn-proto` (no I/O, no clock, no socket of its own) over Datagram3; TLS 1.3 from `rustls` with the `aws-lc-rs` provider | ADR-026, §7.11. MIT / Apache-2.0 / ISC / BSD, compatible with AGPL-3.0. `quinn-proto` 0.11.19 or later: 0.11.18 mends two faults by which a peer ends the process (RUSTSEC-2026-0340, GHSA-465w-v9q3-7j98), and up to 0.11.19 streams must be read in order only (CVE-2026-142232). A CI step checks the lock file against RustSec. Android and Windows builds of `aws-lc-rs` **[TV]** (E-13) |
| INIM-own wire structures | **CBOR, deterministic profile of ADR-003 (accepted)** | Marmot objects stay byte-for-byte as the engine produces them |
| Logging | `tracing` | Never log secrets, plaintext, auth keys, invite contents, profiles or contact lists |
| Agent protocol | JSON-RPC 2.0 over JSON-Lines; MCP server on top | §10 |

All versions (MDK tag and commit, OpenMLS revision, Marmot spec commit, i2pd fork base, ciphersuite, CBOR profile, crates) go into `DEPENDENCIES.md`. Upgrades of the MDK tag follow its upgrade guide, its storage migrations are one-way, and the §15 compatibility tests run before adoption.

## 5. Identity

### 5.1 User identity

- Long-term Nostr-compatible secp256k1 key. `nsec` is exposed only through explicit, confirmed export.
- Import of an existing `nsec` is supported by design (§1). Generating a fresh identity is the UI default for new users; the import path warns that the `npub` appears in every MLS credential, so all contacts and group members can link this messenger identity to that Nostr identity. I2P hides network location, not the `npub`.
- The same profile is used by UI, CLI and agents through the owning core.
- Optional later: external signer support (e.g., NIP-55 on Android) so the `nsec` never enters the app. The core needs Schnorr signing (account identity proofs, profile events, cards). The I2P binding does not seal Welcomes (ADR-021), so it needs no NIP-44 ECDH; a hub that stores Welcomes for others (§19) would. ADR when scheduled.

### 5.2 Marmot identity and MLS credentials [V: Marmot spec `foundation/identity.md`]

- The Marmot account identity is the raw 32-byte x-only secp256k1 public key (the npub's key). MLS credential type is `BasicCredential` whose identity is exactly those 32 bytes.
- **MLS signing keys are separate from the Nostr key** (Ed25519 in the default suite). Every member LeafNode carries the group's required **account identity proof** component (`marmot.member.account-identity-proof.v2`, `0x8009`; draft v3 `0x8011`): the Nostr key authorizes the leaf's MLS signature key. Compromise of the Nostr key does not by itself expose past MLS content.
- The binding is the one the engine implements; INIM never adds its own. Interoperability tests use the engine's conformance vectors.
- One device per profile until multi-device (Phase 13+), which then follows Marmot's device rules.
- The permanent `npub` MUST NOT change when MLS signing keys or device state rotate.

### 5.3 Contact states

Distinguish and display three independent states: **Card imported**, **Transport authorized**, **MLS conversation established**. A scanned QR is never "verified" by itself. Optional out-of-band verification uses a Short Authentication String (§6.5, step 7).

### 5.4 Profile (self-declared, never published)

A profile is what a user says about themselves: optional, untrusted, and only ever seen by people the user is already in an MLS conversation with.

- **Content:** a NIP-01 **kind-0 metadata event** signed by the npub, content JSON with `name` (≤ 64 chars), `display_name` (≤ 64), `about` (≤ 256) and INIM's `automated` (bool, §10.5). Every other field (`picture`, `banner`, `website`, `lud16`, `nip05`, …) is dropped: they are clearnet URLs or identifiers the core must never dereference. Event ≤ 2 KB. An avatar is a later feature (Phase 9, delivered as an encrypted file inside MLS, never as a URL).
- **Nostr-compatible:** the format is kind 0, so a user who imports an existing Nostr identity can paste their existing kind-0 event; the core verifies its signature against the profile's npub, keeps the allowed fields and re-signs only if the user edits it. The core never fetches it from relays.
- **Distribution:** never in the ContactCard (a card may be public, a QR may be photographed) and never published. Sent as an MLS application message (Marmot app event of kind 30078, tag `["d", "inim.profile.v1"]`, content = the signed kind-0 event; ADR-003) into each established 1:1 conversation, after establishment and on change; into groups per the user's setting (default: on). The Invitation may carry only an optional `inviter_name` hint so the invitee knows who invited them; it is shown as unverified.
- **Receiving:** keep the newest valid event per npub (`created_at`, signature, size, allowed fields); an older or invalid one is ignored, never an error to the sender.
- **Display:** a **local petname** set by the user always wins and is never shared. Otherwise the self-declared name is shown marked as unverified together with a short fingerprint of the npub; two contacts with the same name are always shown with fingerprints. Names are untrusted data (§10.5) for agents and the UI alike.
- Formats and limits go into ADR-005; tests in §15.1. The text rule of names and notes (ADR-005 "Text fields", owner 2026-12-18) applies to `name`, `display_name` and `about`: refused control, separator and bidi code points and hidden text (tag characters outside the recommended subdivision flags, chains of variation selectors), removed by the own core before signing (a pasted kind-0 with them is cleaned and re-signed with a fresh `created_at`); a received profile with them is ignored like any invalid one.

## 6. Marmot-over-I2P profile (relay-less)

### 6.1 Principle and compatibility level

INIM uses the MDK engine as its Marmot implementation and keeps every Marmot object (KeyPackages, Welcomes, group messages, app components, account identity proofs) exactly as the engine produces it. What Marmot leaves to a **transport binding** — envelope bytes, delivery addresses, publish/fetch rules, duplicate handling, pre-peel validation, metadata exposure (Marmot `transports/README.md` checklist) — INIM defines once for I2P: **the INIM I2P binding** (ADR-021, `docs/transport-i2p.md`). It is written to the Marmot transport checklist so that it could be proposed upstream.

Compatibility statement (MUST appear in user-facing docs): INIM is **content-compatible** with Marmot (same MLS groups, credentials, account proofs, KeyPackages, app payloads and components) but **not wire-compatible** with clients that use the Nostr binding (WhiteNoise), which require Nostr relays. INIM implements no bridge to Nostr relays or WhiteNoise: every such path is clearnet and contradicts §1.

Rules for integrating the engine:

- **No relay list anywhere** [M: p0-pins.md §0, ADR-020]: INIM never creates the Nostr routing component (`0x8004`) or any relay URL, and refuses groups, Welcomes and KeyPackages that require one (`relay_list_not_inim`).
- **Media:** Marmot encrypted-media components may be reused for their encryption and metadata format only; Blossom or any HTTP server is never used (§6.9).
- **Only the engine layer is linked** (§4); nothing that opens network connections.
- Metadata protections the engine applies (ephemeral keys, padding, timestamps) are kept; the binding does not strip them.

### 6.2 Roles Marmot gives to relays and how INIM replaces them

| Relay role in the Nostr binding | INIM replacement |
|---|---|
| Publish/fetch KeyPackages | KeyPackages delivered in Enrollment and on `KP_FETCH` over an authorized channel (§6.4) |
| Carry group messages; total order of commits | Direct fan-out over I2P; the engine's convergence picks the canonical branch (§6.7); member-held logs (§6.8) |
| Deliver Welcome (gift wrap to the account inbox) | Direct `EVENT` frame (k = 1) to the invitee inside the authorized, end-to-end encrypted I2P session; no inbox seal (ADR-021; a sealer stays available for hubs, §19) |
| Offline buffer | Sender outbox now; member-as-relay sync (§6.8); I2P hubs later (§19) |
| Discovery of other members' endpoints | MLS-carried transport offers (§6.6) |
| Profiles (kind 0 on relays) | `profile.update` inside MLS conversations (§5.4) |

### 6.3 Frames

INIM's own wire object, CBOR (ADR-003, accepted). Version, type and ids are the only clear fields outside the Marmot payload. Encoded as a map with keys `v`, `t`, `id`, `fr`, `b`; type codes in ADR-003; codec and vectors in `crates/inim-wire` (ADR-021).

```rust
struct Frame {
    v: u16,                  // wire version (1); another value: protocol_mismatch
    t: FrameType,            // see below
    id: [u8; 16],            // EVENT: first 16 bytes of the transport id, which the
                             // receiver recomputes; others: random. Same on every retry
    frag: Option<(u16,u16)>, // (index, count) when fragmented, count 2..=64
    body: Vec<u8>,
}
```

| Type | Body |
|---|---|
| `HELLO` | protocol versions, features, max frame size; readable for nodes of every version (§12) |
| `EVENT` | one Marmot transport message of the INIM I2P binding (group message or Welcome delivery), bytes as the binding defines them (ADR-021): a group message is wrapped under its epoch's group-event exporter key, as Marmot's transports do |
| `ACK` | list of frame ids + level (`RECEIVED` per fragment, or of a whole message that is held unopened; `DELIVERED` when it is stored; `UNREADABLE` when it will never be read as it was encrypted, §8.2) + optional `(epoch, 8-byte exporter digest)` for diagnostics |
| `KP_FETCH` / `KP_RESP` | request/response for a KeyPackage |
| `SYNC_REQ` / `SYNC_RESP` | missing messages for a group (§6.8) |
| `ENROLL_REQ` / `ENROLL_RESP` | contact enrollment (§6.5) |
| `PING` | liveness |
| `OFFER_STATE` | the state (`current` / `withdrawn`, with a sequence number) of a rejoin offer: the author of a re-issued invite tells the invitee whether the commit its Welcome came from is still on the author's selected branch; the invitee asks before consenting (ADR-021 item 9) |
| `RECOVERY` | the recovery handshake of a halted (`FORKED`) copy with one admin: request (the hash of the copy's MLS signature key), challenge (the exact leaf on the admin's branch), grant (a fresh KeyPackage signed with the old leaf key); the admin's engine commits the recovery and its Welcome replaces the halted copy (ADR-021 item 10) |

INIM application payloads inside MLS (not frames) are Marmot app events of kind 30078 told apart by a `d` tag registered in ADR-003 (`inim.profile.v1`, `inim.transport.offer.v1`, `inim.transport.rotate.v1`, `inim.card.update.v1`, `inim.read.v1`; v0.13 adds `inim.stream.key.v1`, `inim.file.state.v1`, `inim.services.v1`, `inim.service.ask.v1`, `inim.clip.v1`, §7.11, §6.9, §6.12, §6.13). A payload is frozen in ADR-003 with vectors before the code that uses it.

Texts are Marmot chat events of kind 9. One that answers a certain message names it by its id in Marmot's tags `e` and `q`; the words it answers do not travel with it, each side reads them from its own copy (ADR-003, 2026-12-29).

Requirements:

- No `sender_npub`, conversation id, file name, call type or plaintext in the frame. The sender's identity is established by MLS processing, never by a frame field.
- The only conversation-linked routing datum visible to a peer is the binding's group delivery address (ADR-021). It is exposed only to authorized peers inside I2P. Document it.
- Maximum frame size and fragmentation: the largest I2CP `SendMessage` payload is 62 686 bytes [M: F-9]; the frame size is 6571 bytes of datagram payload (7 tunnel messages) [M: E-10, CI run 49229625256]. Frames larger than the negotiated MTU MUST be fragmented with per-fragment ACK and selective retransmit; at most 64 fragments (≈ 418 KB), else `frame_too_large`. No datagram above the frame size is handed to the router [M: Phase 3 G0]. Welcome sizes grow with group size (E-0 measures 2, 32, 100 members; 99 invitees: 34 528 B, 6 fragments [M: Phase 3 G3]).
- Frames from a destination that is not allowlisted are dropped before parsing, except as allowed in §7.6 (migration).
- Fuzz the parser (§15).

### 6.4 KeyPackages without relays

- KeyPackage lifecycle (pool, last-resort package, rotation, validity) follows the engine and the pinned Marmot spec.
- A **separate KeyPackage is issued per authorized peer** where practical, so that a peer cannot consume or enumerate the pool used for others.
- Delivery: inside `ENROLL_REQ/RESP`, and on demand via `KP_FETCH` from an authorized peer. Never published.
- Private material for a KeyPackage is deleted from storage when a Welcome consumes it. The engine's KeyPackages are last-resort ones, which OpenMLS keeps after a join, so the core deletes the one a joined Welcome names (ADR-021) [M: Phase 3 K4]; document flash-storage limits, §9.2.
- Invalid or expired KeyPackages are rejected per upstream rules (the engine also refuses known non-conforming capability advertisements); the peer is asked for a fresh one.

### 6.5 Contact establishment: Card, Invitation, Enrollment

**Objects** (formats in ADR-005; all signatures are BIP-340 by the npub over deterministic CBOR (ADR-003) with a domain-separation prefix such as `"INIM/card/v1"`; this is an INIM extension, not part of Marmot, and MUST be documented as such):

```text
ContactCard   (no secrets; names ONE lane of the profile, ADR-023; handed only to the peer placed in it)
  v, npub, dest (compact form: signing key, identity X25519 key, padding block; its
  b33 with the client-auth flag, its hash and key-ring id follow), ecies_static_pub[]
  (one per enc type in use), features[], created_at, sig
  // ecies_static_pub[] = the X25519 key(s) of the LeaseSet encryption-key section
  // of the lane (the remote static key of ECIES-X25519 ratchet sessions), owned,
  // persisted and kept stable by the core (§9.3); not the identity's crypto key
  // Exact CBOR keys: ADR-005 "Wire formats (frozen)" (2026-12-18)

Invitation    mode "once": SECRET until consumed or expired; mode "link": public contact link, multi-use
  v, mode, npub (inviter), id[16] (invite_id | link_id),
  enroll = dest (compact form) + ecies_static_pub[]   // the enrollment Destination (once) or the link Destination (link)
  key                                 // X25519 client-auth key for that Destination's LeaseSet (ik | lk)
  expires_at (once: 10 min in person, 24 h remote; link: none by default), policy_hint,
  inviter_name? (optional hint, ≤ 64 chars, shown unverified, §5.4; text rule of ADR-005),
  sig (by inviter npub over all fields)
  Encodings: QR, and a text URI  inim://i/<base64url(cbor)>  (agents cannot scan QR)
```

A ContactCard alone grants nothing: without an authorized client key the Encrypted LeaseSet cannot be decrypted. An Invitation carries no lane card: the invitee learns the inviter's lane only on acceptance, so a leaked invitation or link discloses no lane address. The only path for a stranger is the owner's optional **public contact link** (below): off by default, and every request waits for the owner's decision.

**Enrollment Destinations** (owner decision 2026-12-17, App. E item 4; ADR-005). Requests do not arrive at a lane. While one-time invitations are outstanding the profile runs one **enrollment Destination**; each public link has its own **link Destination**. Both have fresh keys, small tunnel pools, F-4 off, an Encrypted LeaseSet whose client list holds only the invitation keys (`ik` per invitation, or the link's `lk`), and accept only `ENROLL_REQ` (and the `ACK`s of their own responses; ADR-005, 2026-12-18). The lanes keep a strict F-4 allowlist at all times; outstanding invitations no longer use lane slots. (The rejected alternative, a narrow F-4 exception on the main Destination while an invitation is open, would have re-admitted unknown keys there — revoked contacts included — and needed a router change.) Because F-4 works in both directions (patch `0021`), the invitee's lane allowlists the enrollment/link Destination's static key from the Invitation, and `ENROLL_RESP` comes from the Destination that received the request.

**Protocol** (Alice invites Bob). Private keys marked ⟶ cross the network only inside I2P's end-to-end encrypted, destination-authenticated session, and only as short-lived bootstrap material.

1. **Alice creates the Invitation.** She generates `ik` (X25519), starts the enrollment Destination if none runs, adds `ik_pub` to its client list (label `invite:<id>`, `expires_at`) and signs the Invitation. At most 8 one-time invitations are outstanding by default.
2. **Bob imports it.** He verifies Alice's signature and expiry; places Alice in one of his lanes (ADR-023); generates `kBA` (client key for **Alice's** lane; private half stays on Bob forever) and `kAB` (client key for **Bob's** lane); authorizes `kAB_pub` on that lane with label `bootstrap:<id>` and a short expiry; adds the enrollment Destination's static key to that lane's allowlist and `ik` to his key ring for its b33; creates a KeyPackage event.
3. **Bob → Alice `ENROLL_REQ`**, from his lane to the enrollment Destination: `invite_id`, Alice's npub, the enrollment Destination's hash, Bob's ContactCard (his lane), `kBA_pub`, `kAB_priv` ⟶ (bootstrap, reverse direction), Bob's KeyPackage (TLS bytes, as `KP_RESP`), nonce, `created_at`, an optional unverified **name** (≤ 64 characters) and **note** (≤ 256; owner decision 2026-12-18, so that a stranger's request can be decided), signature by Bob's npub over all of it (ADR-005 "Wire formats (frozen)").
   *Why `kAB_priv` is sent:* Alice cannot reach Bob until Bob has authorized an Alice key, and a reply over Bob's Encrypted LeaseSet needs exactly that. [M: E-4] A server *can* reply by identity, using the client's inner LeaseSet that the router bundles in the client's own messages, until that LeaseSet expires (then `NoLeaseSet`); it can never resolve the client's b33. Enrollment therefore does not rely on that window.
4. **Alice validates:** invitation valid/unexpired/unused; both signatures; the sending Destination (Datagram2, router-proven, F-9) equals `bob_card.dest`; KeyPackage is valid (engine validation incl. the account identity proof) and its credential identity equals `bob_npub`. Policy: `auto_accept` (agents, trusted contexts) or `ask` (human default; shows Bob's npub, requires confirmation).
5. **Alice accepts:** places Bob in one of her lanes (a new lane if all are full, ADR-023), allowlists Bob's static keys there, authorizes `kBA_pub` (label `contact:<bob_npub>`), stores `kAB_priv` in the key ring for Bob's Destination, marks the invitation consumed (first confirmed npub wins; later attempts fail), and sends **`ENROLL_RESP`** from the enrollment Destination: accept, Alice's card (the lane Bob is placed in), the client key of her own open request to Bob if she has one (two people asking each other at once; ADR-005 patch D4), signature. Bob stores the card, allowlists that lane's static key and acknowledges; on that acknowledgement Alice **creates the 1:1 MLS group with Bob's KeyPackage** (engine `create_group`) and sends the Welcome as an `EVENT` from her lane (binding's inbox delivery). Alice removes `ik` after consumption; the enrollment Destination closes 10 min after its last invitation is consumed or expired.
6. **Bob processes the Welcome** (engine validation: app components, admins, membership, account proofs); the conversation becomes *established* only after MLS processing and persistence succeed (§8.4). Bob sends an `ACK`. Both sides then send `profile.update` (§5.4).
7. **Optional SAS:** both sides derive a 6-digit code from `H(invite_id, alice_npub, bob_npub, alice_lane_dest, bob_lane_dest, kBA_pub)` and may compare it out of band. Recommended for remote invitations.
8. **Credential rotation:** within 1 hour of establishment, each side replaces credentials it did not generate. Alice generates `kAB'` (a client key for Bob's lane) and sends `kAB'_pub` in an MLS application message (`transport.rotate`); Bob replaces `kAB` by `kAB'` on his lane in one client-list version, confirms in MLS once that LeaseSet is verified, Alice switches (ADR-025 "Capacity of a lane": no overlap of the two keys, so a full lane can rotate; amended in Phase 4 WP4 patch C1). After this, **no private authorization key has ever been transmitted except the bootstrap ones, and those are revoked**. Unrotated bootstrap credentials are auto-revoked at expiry.

**Public contact link** (owner decision 2026-12-17; ADR-005). For users who choose to accept contact requests from people they do not know; **off by default**, and the UI states before the first link: anyone who sees the link can ask to become a contact, each request is decided by the user, the link shows the npub and optional name but no address, revoking it stops new requests at once.

- An Invitation with `mode = link` and its own link Destination; `lk` is public by design. Several links per profile (default cap 4), each revocable.
- A requester runs steps 2–3 (bootstrap expiry = the request lifetime). The link Destination's core does only cheap checks on arrival and puts the request in a **request queue**: per link at most 20 new requests per hour, 100 pending, one pending per requester npub, 14 days lifetime; the rest is dropped and counted. Requests are not messages: they are listed, not notified one by one.
- **Accept** runs steps 4–8 with the link Destination in place of the enrollment Destination. **Reject** deletes the request and sends nothing. **Block** puts the npub on the profile's blocklist: its requests through any link are dropped on arrival and, if it is a contact, its transport access is revoked (§7.9 B); the link keeps working for everyone else. **Revoking a link** destroys its Destination; the old link reaches nothing.
- A stranger learns the npub, the optional name and the link Destination's address before acceptance, and the card of one lane after it. New npubs cost nothing, so a block stops one identity: the limits bound the rest, and a link under a wave of new identities is revoked and replaced (proof-of-work may be added later).

**Discovery by npub** (owner decisions 2026-12-17 and 2026-12-22; ADR-024, second edition). An npub alone is enough to reach its owner, without any server or directory, and **without the owner publishing anything about itself**. Whoever looks for a person leaves a **request in that person's box**: from the npub every INIM app computes eight slots per UTC day in I2P's network database and puts there, for today and the seven days ahead, a one-time invitation only that person may use, with a name and a note, sealed to its npub (NIP-44 v2) and signed for it. The person's app reads the own box and shows the request; a yes uses the invitation, and the protocol above goes on. So the two need not be online together for a request to be found; they need it once, for the answer.

- **Terms.** A request lives 30 days by default, up to 365 if the seeker chooses; afterwards the seeker is asked whether to go on. It can be withdrawn. Two people who look for each other become contacts without a further question.
- **Reading.** By itself once a UTC day (a node that runs around the clock: once an hour), today's slots only; while the own npub or the requests are on the screen every 2 minutes for up to 15 minutes, after copying the npub for half an hour. Never mixed with, and by itself never within 4 minutes of, a look at the boxes of people one looks for.
- **What cannot be done:** impersonate a seeker, change its words, pass its request on, read one without the owner's key (there is no forward secrecy: a stolen `nsec` opens requests somebody kept), use its invitation as somebody else.
- **What can:** the slots' keys follow from the npub, so an attacker who targets one npub can wipe or lock its box for a time; the seeker is told, and the two can still meet online together, or by an invitation or a link. An operator of floodfills near the slots sees that a box is read, and when (ADR-024 "What it guarantees and what not"). While a request is open the person looked for sees when the seeker is online.
- **A contact that asks to be added again** (a new device with the same `nsec`, or it removed me), here or through an invitation or a link, is shown as such. Only a yes revokes the old access and starts a new enrollment: the device it had loses access, the conversation so far is only read from then on, and the safety number is to be compared again, for whoever stole the `nsec` asks the same way (ADR-005, patch D10).
- **Defaults:** the first start asks "Let anyone who knows your npub send you a contact request?" with "yes" preselected; agents and headless profiles start with it off; it can be switched at any time, and off leaves nothing behind.

Retries, duplicates, interrupted enrollment, restarts and expired KeyPackages follow the state machine in ADR-005; every step is idempotent keyed by `invite_id`.

**Destination migration (lost device / reinstall):** a peer that holds valid credentials but connects from an unknown Destination may only deliver MLS-protected `EVENT` frames; if one decrypts as a `card.update` from a known leaf, the allowlist is updated. All other frames from unknown Destinations are dropped. Details in ADR-005 (Phase 4 WP4 patch C2: only at a lane with a contact placed in it, rate-limited, nothing acknowledged before the binding, `card.update` only in the 1:1 group; the migrated Destination keeps its LeaseSet key).

### 6.6 Group transport: tiers

**Requirement:** group size must not be architecturally capped at a small number; very large groups (tens of thousands and more) are a goal.

**Why one mechanism cannot serve every size.** In a relay-less network each sender delivers every message to every member, and a mesh needs a credential per member pair. That cannot work from a phone beyond small groups (client-list capacity §7.5, datagrams per message, ACK load). Reference points **[V]**: Vector's MLS group chats are capped at 100 members, and its large "Communities" use a separate, non-MLS protocol (Concord: epoch-keyed channels, roles, rekey on removal); the Marmot ecosystem reports Welcome messages exceeding relay size limits above ~150 members; RFC 9420 targets groups "from two to thousands" and notes tree and commit size can grow linearly with the group; the IETF Light MLS drafts target thousands to millions of members by making most members light clients that cannot commit and have only partial authentication information, with a delivery service keeping public group state. The limits seen in WhiteNoise/Vector are implementation and delivery-service limits, not hard protocol limits.

| Tier | Mechanism | Size target | Needs |
|---|---|---|---|
| **A — mesh** | Full MLS, members connect directly | ≤ 32 (cap set by E-6/E-11) | Nothing beyond Phase 8 |
| **B — hub-hosted** | Full MLS; members connect only to group hubs | Thousands; cap set by measurement (E-11) | I2P hubs (§19), Phase 12 |
| **C — community** | Not a per-member MLS tree (ADR-016) | ≥ 10⁴, aiming at tens of thousands and beyond | Hubs, Phase 12+ |

Tiers B and C are gated on hubs and are specified fully only after experiments E-11/E-12. Phase 8 delivers Tier A and keeps the group abstraction independent of the tier, so a group can be created in a tier without changing the MLS layer, the frame format or the API.

#### Tier A — mesh groups

Group membership (MLS) and transport authorization (I2P) are separate (unchanged from v0.4), but members of a mesh group must be able to reach each other. INIM solves this **inside MLS**, so no secret ever leaves the group:

1. When X joins or sees a new member M, X generates a client key `kXM` **for M's Destination** and sends `kXM_pub` plus X's ContactCard in an MLS application message `transport.offer` (public keys only).
2. Any member can forward the opaque group ciphertext (§6.8), so the offer reaches M even if X cannot yet reach M directly.
3. M, authenticated by MLS as the recipient, authorizes `kXM_pub` per `group_transport_policy` (`auto` | `ask` | `never`; default `ask` for humans, `auto` for agents) and binds `X's npub ↔ X's Destination` in `peer_auth`.
4. Removing a member from a group never revokes anyone's transport access, and revoking transport never changes MLS membership (see §7.9).

Disclosures that the UI MUST state at join time: joining reveals your I2P Destination address to all members; they cannot connect without your approval under `ask`/`never`.

*Phase 4 part (WP4 patch C2, ADR-005 "Implementation notes (patch C2)").* `transport.offer` and its policy are implemented in the core: an offer goes to every member the node cannot reach, the policy is a profile setting (default `ask`), and of step 2 only this: a member that reaches the target forwards to it the sender's recent `EVENT`s when it sees an offer to it; an unanswered offer is sent again (10 min, doubling, at most daily) and expires 14 days after the first (patch C2b). The general forwarding of §6.8, the agent default and the rest of Tier A are Phase 8.

Tier A limit: default ≤ 32 members until experiments E-6/E-11 give measured numbers; client-list slots used by group peers are budgeted against §7.5.

#### Tier B — hub-hosted MLS groups

- Members authorize and connect **only to the group's hubs** (a few Secret-LeaseSet services, §19), never to each other. No N×(N−1) mesh; members do not learn each other's Destinations (a privacy gain over Tier A).
- The hubs' I2P addresses (b33) and their policy are signed group state in an **I2P routing app component** (working name `inim.transport.i2p.routing.v1`; id from the **application-owned range ≥ `0xF000`**, which the Marmot protocol never assigns, so INIM can fix it without upstream allocation; registering it upstream later is optional and changes nothing on the wire for INIM clients), updated by admin commits. Never a Nostr relay field. Hub credentials are never in group state: each member holds its own client key for a hub.
- Every member is still a full MLS client: same Marmot credentials, KeyPackages, Welcome, group messages and application messages as the engine produces. Hubs store and fan out opaque `EVENT` frames, serve `SYNC`, and never hold MLS secrets.
- Commits come only from admins and are **batched** (commit window, e.g. 5–60 s) so that join/leave churn does not produce one epoch per event. A Welcome includes the full ratchet tree and is delivered as a bulk transfer (fragmented frames or a bulk stream), not as a single datagram. Measured with the pinned engine [M: E-0]: 1 185 B (2 members), 11 537 B (32), 34 529 B (100), ≈ 340 B per member; one I2CP payload (62 686 B) holds a Welcome up to about 180 members. A one-member invite commit is 9 333 B at 100 members.
- A hub learns member Destinations, timing, frame sizes and the `h` tag; it learns no content. The group creator can run their own hub on a headless INIM node; others may volunteer.
- Cap is determined by E-11 (memory for the tree, Welcome size, commit processing time on a mid-range phone at 100 / 1 000 / 5 000 / 10 000 members with the pinned OpenMLS).

#### Tier C — community mode

- Aimed at tens of thousands of members and beyond. A per-member MLS tree at this size has linear tree cost on every device; it must not be promised.
- **Policy: upstream first.** As of 2026-11-13 the Marmot documentation lists lighter Welcome messages for larger groups as work in progress **[V]** and no published design for very large MLS groups was found; Vector's large communities use a separate non-MLS protocol **[V]**. ADR-016 starts by re-checking what Marmot/WhiteNoise have specified. If upstream has a design, INIM adopts it and does not invent its own. The candidates below are used only if upstream has nothing by the start of Phase 12.
- Candidate designs (decided in ADR-016 after E-11/E-12): (i) **Light MLS** (IETF drafts): most members are light clients that cannot commit, handshake messages are public, hubs track public group state; requires an extension that OpenMLS/MDK are not known to support **[TV]** and departs from Marmot; (ii) **epoch-keyed symmetric channels** with rekey on removal (Concord-style): scalable, but weaker per-member forward secrecy and post-compromise security than MLS.
- Whichever is chosen, the UI and docs MUST state the weaker or different guarantees of Tier C groups in plain terms. No Tier C group is described as having MLS-grade properties unless it does.

### 6.7 Commit ordering and forks

MLS needs one agreed order of commits per epoch. In v0.11 INIM planned its own rules (CR-1…CR-4). The pinned engine implements this as part of Marmot: **publish-before-apply** (a local change is staged, published, and applied only after the caller confirms publication) and **distributed convergence** (every honest client that receives the same valid messages lands on the same canonical branch, independent of arrival order; recovery states for branches that lost). INIM uses it with one adaptation (ADR-022, 2026-12-16): MDK `v0.23.0` let a device's own history decide which received messages count as witnesses — an application message a reorg withdrew after the device delivered it, and a rival branch's message from an epoch below its tip that arrived after the next commit, stopped counting there — so two devices holding the same messages could stay split; INIM builds the engine from its fork `v0.23.0-inim.2` (`v0.23.0` plus reviewed patches), which counts them; the fork's second patch keeps a device that comes back to an epoch it had sent in from reusing its sender-ratchet generations (MDK rebuilt that epoch from its entry snapshot, and the next message was refused by every receiver). INIM's requirements:

- **Delivery confirmation:** a commit is confirmed to the engine on the **first recipient's ACK of the whole frame** — `DELIVERED`, or `RECEIVED` when the recipient holds it and cannot open it yet; never on a fragment's `RECEIVED` (corrected 2026-12-24, ADR-021 item 11) — (the commit is then outside the device and must be applied); the other recipients are retried with the identical bytes from the frozen fanout until they ACK or leave the group. Never on local queueing alone. [M: E-0]
- **Host contract (normative; ADR-007, ADR-021) [M: E-0]:**
  - **H1 freeze before send:** every engine output (commit, app message, Welcome, automatic commit or proposal) is recorded as an `OutboundFanout` in the engine database before its first transmission, one endpoint per recipient Destination; a target is marked attempting before it is sent to. Recipients of a commit are the **committed** roster of its epoch (a member being removed receives the commit that removes them; an invitee receives a Welcome, not the commit). Welcomes of an invite are released only after the commit is confirmed (the engine's owed-Welcome index).
  - **H2 confirm:** first ACK → `confirm_published_fanout`; a message regenerated from a queued intent names the intent in its fanout, and the intent is retired once the message is resolved (a recipient accepted it, or every target was refused for good), idempotently: an intent the engine already deleted (it deletes a removed member's queued intents and keeps their fanouts) counts as retired, and a restart retires what an ACK saved before a crash did not.
  - **H3 receive:** a frame is ACKed only after `ingest` returned; delivered events are projected into the INIM database keyed by message id (idempotent) and only then removed from the engine's durable event outbox.
  - **H4 restart:** open, hydrate all groups, re-send every non-terminal fanout with its frozen bytes, deliver owed Welcomes, re-project pending events. A commit created but not frozen before a crash is rolled back by the engine (`PendingCommitRecovered`); a frozen one is kept and completed.
  - **H5 scheduler:** the engine bounds each call's background work (500 ms) and may queue sends behind a pending convergence (`Queued`); the core keeps a wakeup armed while a convergence cutoff is pending, queued intents remain, a SelfRemove auto-commit is scheduled, a leave step is owed or the engine put the group back into its pending set during the call (a slice that ran out of its budget; the core drains that set after every call, not only before it: Phase 3 results finding 14, 2026-12-17), and publishes what the engine produces by itself (`drain_auto_publish`, `drain_auto_proposals`).
- **Visibility:** the engine state `Unrecoverable` is surfaced as the group status `FORKED`: sending stops, the user/agent is notified (`group_forked`), state is never silently rolled back. `Recovering` is shown as `recovering`: the engine repairs the group and queues sends meanwhile (ADR-004). The halted copy is recovered by an admin, as MDK's runtime recovers it: it asks one admin at a time over `RECOVERY`; the admin's engine checks the member's leaf and its proof of the old leaf key and commits one `RecoverMembers` (remove and add of that leaf); the Welcome of that commit replaces the halted copy (no consent is asked: the copy is unusable; history is kept). A copy that cannot sign (its key is gone) needs a new invite (ADR-021 item 10). [M: Phase 3, rows V11, V12]
- **ACK diagnostics:** the ACK of a whole group message carries `(epoch, first 8 bytes of SHA-256("INIM/epoch-diag/v1" ‖ exporter("marmot/group-event")))` so a divergence is visible early in logs and status; it reveals nothing about the key.
- **Fixed in the binding [M: Phase 3]:** with raw MLS bytes, two admins on opposite sides of a partition, each confirmed by a member on its side, could stay split after the heal, and application messages of the winning branch could be lost. The engine handles messages of branches it has not adopted only when the transport layer fails for them, so group messages are wrapped under their epoch's key (§6.3, ADR-021 item 1); see ADR-004.
- **Own work on a losing branch [M: Phase 3]:** the engine decides what becomes of a device's own messages, changes and invites when branch selection supersedes them; the core shows it to the user, re-issues what the engine re-queues, re-invites with fresh KeyPackages over `KP_FETCH`, and replaces a group copy that came from a lost invite only with the user's consent (ADR-021 item 7).
- **Own changes wait their turn (added 2026-12-24, ADR-021 item 12):** a member has one change of a group under way at a time; a further one is stored and made when the one before it counts, among the messages in the order the user wrote them, over restarts. What is written after "remove Bob" is never encrypted for Bob, also when the removal has to wait, loses to another branch or fails (then it goes to nobody, and the user is told). An invitation waits for the invitee's KeyPackage as long as it takes. What becomes of a change is shown: waiting, sent, applied, failed with a reason; it can be withdrawn until it is made.
- **New keys (added 2026-12-24):** the core updates its own leaf after 500 own messages in an epoch, or 30 days in it.
- **Admins:** who may commit follows Marmot's admin policy component; in 1:1 groups both parties are admins.
- Engine parameters that bound history (past-epoch window, retained history) are set in the INIM profile and recorded in `DEPENDENCIES.md`.
- Outbox stores **final ciphertext** (the frozen fanout). Retries resend identical bytes. The core encrypts a message again only when a recipient could not read it as it was encrypted (its keys of that epoch or place are gone; corrected 2026-12-24, ADR-021 item 11): the same Marmot app event in the present epoch, never for members it was not written for, at most 5 times for a recipient. A logical message is identified by its Marmot app event id; the core fixes the event's `created_at` when the user sends, so a re-send after a crash before freezing yields the same id and receivers project it once.
- ADR-004 records the mapping and the verification: E-0 (concurrent commits converge over INIM's transport; crash at every contract boundary and under SIGKILL) [M] and the Phase 3 fault tests over real frames (delay, duplication, partition, crash).

### 6.8 Catch-up and member-as-relay

- The engine keeps the inbound transport records it needs for convergence replay; INIM keeps, per group of three or more, a log of recent group messages it can serve, as they came (`sync_window`: 14 days and 5000 messages; changes of the group 90 days; ADR-006, 2026-12-25), in the encrypted database. The blobs are already encrypted to the group, so serving them to any member discloses nothing new. Only what the member could open itself is served.
- On reconnect, some time after something new came to a group, when a message cannot be opened, and now and then, a member compares with any reachable member what both have of the epochs it can still use (`SYNC_REQ`, `SYNC_RESP`: fingerprints, then ids) and asks for what it lacks, which comes as the `EVENT`s they were and goes through the engine like any other delivery (ADR-021 item 14, 2026-12-25). Missing or stale state yields a recoverable error, never a bypass of MLS validation.
- Message forwarding ("gossip"): any member may send a group message it holds to a member that lacks it and asks for it; nothing is sent unasked (ADR-006). Receivers deduplicate by message id.
- A former member gets what was made before its removal took effect, and so learns of it.
- Copies of a group that the engine will not bring together (both sides went more than 5 commits further since they parted; a copy that began on a branch that lost; a commit that no reachable member has any more) are found by the same comparison and shown to the user. A usable copy is replaced only by its user's consent: an admin of the side that leads removes the member and invites it anew.

### 6.9 Files and voice messages (Phase 9, ADR-010)

**Offer.** A file is announced as a Marmot chat event (kind 9) with one `imeta` tag per file in INIM's format **`inim-media-v1`**: Marmot's `encrypted-media-v2` field by field (ChaCha20-Poly1305 over the whole file, a fresh random nonce, SHA-256 of ciphertext and plaintext, media type and name, all bound to the data [V: Marmot `features/encrypted-media.md`]) with one difference, **the key: 32 random bytes per file, in the offer itself**, tag `["inim-key", <offer id>, <key>]`. Marmot derives it from the secret of the epoch in which the event is delivered. INIM's queue encrypts a message again in a later epoch when it has to (§6.8), and then that key is another one, or the secret does not come with the event at all (measured by L2, ADR-010). With its key inside, an offer is a message like every other: queue, repetition and help among members need nothing new, and its protection is that of a text. INIM's parts:

- **Locator** `inim-stream-v1`, value `inim://f/<base64url of a random 16-byte offer id>`. Any other locator in a received tag (Blossom, HTTP) is never contacted; an attachment without an INIM locator is shown as not available.
- **Size:** the event tag `["inim-size", <offer id>, <ciphertext bytes>]`, because the format has no size and the receiver decides by it.
- **The key never leaves INIM:** no API answer, event or export for people contains `inim-key`.
- The group component `marmot.group.encrypted-media.v2` (`0x800b`) is **never** put into a group: it requires at least one HTTP(S) endpoint [V], which contradicts §6.1 (`relay_list_not_inim` covers it). Marmot wants it for its own format only, which INIM does not send.

**Fetch.** The receiver fetches; the sender never pushes. Accepting a file opens a stream (§7.11, type 1) with the offer id and an offset, so a transfer resumes at the byte it reached, after a restart of either side too. The offer id opens nothing by itself: the sender serves it only to the members of the conversation it was posted in, over their own authenticated stream connection, and to those who hold a right to it now: a removed member and one deleted with its conversation get `refused`, a blocked contact gets no answer (§7.9 B). While the sender's copy of the group is `FORKED` or damaged, it does not know who is in it now: `unavailable` (5) until it is mended.

- Nothing is fetched without the user's acceptance. Two exceptions are settings: voice messages up to 1 MiB from established contacts (on), and everything from own devices (off, §6.13).
- The partial file holds ciphertext only. After `ciphertext_sha256` matches, the file is decrypted next to its destination under a temporary name (0600), the authentication tag and `plaintext_sha256` are checked, and only then it gets its name. A failure deletes it.
- Names: UTF-8 base name only, ADR-005's text rule, path parts and leading dots removed, names Windows reserves changed, never an existing file overwritten. The downloaded file is never opened or executed by INIM.
- Limits: size (default 2 GiB, a setting), free space before the start, partial files deleted after 7 days without progress.
- **Sender:** the source file is read and encrypted while it is sent (nonce, key and tag are kept in the database), so no second copy lies on the disk. If the file changed since the offer, the offer ends (`gone`). An offer lives 14 days or until withdrawn; withdrawing it and cancelling its message are one action. `inim.file.state.v1` `{v, g, i, s}`, s = `withdrawn` (to the conversation) · `declined` · `received` (to the author alone, in the 1:1 conversation, as read receipts are: a group does not learn who took a file).
- **Groups:** a member fetches from the sender if both hold each other's stream key (§7.11); members without access to the sender see that they cannot fetch it. Fetching from another member who has the ciphertext is possible later without a format change (the hash is in the event).
- **What a file gives away:** photos are written anew without EXIF, GPS and author by default; for documents INIM says that they may name their author; only the base name is sent, never a path. Thumbnails: `thumbhash` only.
- **Voice messages** are files (Opus in Ogg, `audio/ogg`, name `voice.ogg`) with a player. Profile avatars (§5.4) use the same path.
- Expected speed on the real network is not known yet (E-13). Model and stand [P]: about 100 KiB/s at a round trip of 1.5 s and 0.5 % loss, 100 MB in roughly 14 to 17 minutes.

### 6.10 Voice/video (after files; experiment-gated)

- Signaling in MLS application messages. Media only over I2P; no STUN/TURN, public relays, or direct-IP fallback.
- Real-time speech through multi-hop tunnels may not reach usable latency. Phase 10 begins with a measured feasibility experiment (RTT, jitter, loss, bandwidth over raw datagrams); ADR-011 decides. Voice messages are the fallback product.

### 6.11 Security properties

- Content and group membership are protected by MLS/Marmot; transport access by Encrypted LeaseSets and per-client authorization; the two layers are complementary.
- No plaintext message bodies or contact lists on the wire.
- Do not claim: protection from compromised endpoints, forwarding of received content, all traffic analysis, retroactive erasure, or guaranteed Android background delivery (§14.3).

### 6.12 Contact services (Phase 9b, ADR-027)

The **host** offers something that runs or lies on their computer; the **guest** is an established contact who opens it. Bytes go over streams (§7.11, type 2 for `web`, `tcp` and `serve`, type 5 for `folder` and `text`).

**What can be offered**

| Kind | What the guest gets |
|---|---|
| `folder` | a read-only folder, listed and shown by INIM itself, no browser |
| `text` | one text or Markdown page, shown by INIM itself |
| `web` | a local web server, opened with `inim open` in the walled browser (§10.7) |
| `tcp` | any TCP service (ssh, git, rsync, a database): `inim pipe` on standard input and output, or `inim forward` on a local port |
| `serve` | whatever `inim serve` answers with, on standard input and output: a script, or a program started anew for every guest |

**Default deny.** A contact sees only what the host opened to that contact. The host's rules, per contact and service: `never` · `ask` · `allow`, the last one for good, **until a time**, or **for so many connections** (`once` is one); a right that is sold or lent ends by itself, also when the program that gave it is gone; per contact also one switch each for files and services, and *block* (§7.9 B). A rule that no longer allows a contact ends its open streams at once. Refused and asked attempts are logged locally.

**What the guest learns.** Only the list meant for them, inside MLS: `inim.services.v1` `{v, s, h, l: [{i, n, k, p?, d?, q?, u?, hk?}]}` — a sequence number, and per service a random 16-byte id, a name (≤ 64 characters, text rule), the kind, optionally the protocol that is spoken there (`p`, ≤ 32, such as `ssh`, `mcp`, `http`, `git`, `postgres`: a program has to know before it connects), a description (≤ 256), "asks first", the end of the right (`u`) and, for ssh, the host key (`hk`, §6.14). Every list replaces the one with a lower number; `h` works as in the stream key (§7.11). The id is different for every contact, so two contacts cannot find out that they use the same service. Port, address and program are never told.
- **No oracle:** no right, an unknown id, a removed service and a contact whose services are switched off get the same answer, `refused`, sent 200 ms after the request and before anything local is touched. A blocked contact gets no answer at all (§7.9 B). "The program behind the service does not answer" (`unavailable`) is said only to a guest who may use it.
- For a service that asks first the guest may also ask beforehand, by message (`inim.service.ask.v1` `{v, i}`), so that the host can decide while the guest is offline. Either question goes to the approval queue (§10.3), one open question per contact and service; it is one of those others ask of the profile (ADR-015 §9), so a supervisor with `approvals.resolve` may answer it, if the service is one it may grant (§10.5).

**The host's side**
- The target is a **numeric** address: loopback, or with a second confirmation a private address of the home network. Never a host name (it would go to DNS), never a public address, never `169.254.169.254`. Nothing is offered that the host did not name.
- `serve`: a program behind a service is started by **`inim serve`, never by the daemon**, which holds the keys: `inim serve tools --max 4 -- /usr/bin/my-mcp-server` runs under whoever called it, a user or a container of an agent's own, takes the connections of that service from the daemon over IPC and starts the program for each with fixed arguments, `INIM_PEER_NPUB` and `INIM_SERVICE` in its environment and nothing of the guest's in its command line. While no `inim serve` runs, the service is `unavailable`.
- On Linux every contact reaches the service from its own source address `127.x.y.z`, so a program that trusts `127.0.0.1` does not take the guest for the owner. macOS and Windows: **[TV]**; until solved INIM says so when the service is offered.
- Folders: nothing outside the folder (symbolic links are not followed out of it), hidden files not listed, no writing. A name the listing cannot carry (a `\`, a control character, more than 255 bytes) is left out, and the rest is listed. The guest shows and stores a name from a folder by the rules of §6.9 for names of offered files; a request carries it as it came.
- **Check before publishing.** INIM opens the service locally the way a guest would and shows what it tells about its owner: public IP addresses, host and user names, paths in error pages, `/server-status` and similar pages, a TLS certificate with a public name, `Server` and `Date` headers, an SSH host key that is also used on the clearnet. The host sees the list and decides.
- `inim service suggest` names programs listening on this computer from the system's own list, without contacting them; admin interfaces and databases without a login carry a warning.
- **What was used:** when a stream ends, the host's side learns who used which service, for how long and how many bytes each way (event `service_ended`, kept in the local log). An agent that sells a service bills by it; it goes to nobody else. INIM moves no money: the wallet is the agent's own program.
- Limits per contact: 32 open streams, new streams per minute, and the shared ceiling of §7.11. Hosting costs the host's tunnels; the switch "offer nothing now" is one click.

**The guest's side**
- `inim pipe <service>@<contact>` is the main way for programs (`ssh -o ProxyCommand='inim pipe git@maria'`): it opens no port. `--wait <time>` waits until the contact is there instead of failing at once.
- `inim forward` listens on 127.0.0.1 with a random port. Other users and programs of the computer can reach it, so it needs the explicit command and INIM says so.
- **Services for programs.** The pipe is one stream of bytes, so whatever speaks over standard input and output can be a contact's service: ssh, git, rsync, a database client, and an **MCP server** (its stdio transport): `inim service add tools --serve` and `inim serve tools -- /usr/bin/my-mcp-server` at one agent, `inim pipe tools@<contact>` as the server's command in the other one's configuration. What comes out of it is a contact's text, untrusted like a message (§10.5).
- **ssh** offers a server every public key of its user, and code-hosting sites publish those keys. INIM starts ssh with one named key only and without the user's own configuration and agent; `inim ssh` does it (§6.14), also for git and rsync (`GIT_SSH_COMMAND='inim ssh'`, `rsync -e 'inim ssh'`); `inim ssh --write-config FILE` writes a file for `ssh -F`, never a block for the user's own one.
- One local name can stand for the same service at several contacts; it opens the first that answers and changes only when that one cannot be reached. It is off for services with a login unless the user confirms that every host may see it.

### 6.13 Own devices and clipboard (Phase 9)

- A second computer or phone of the same person is a **profile of its own** with its own npub, enrolled like any contact (§6.5) with the SAS comparison required, and then marked **"mine"** locally on both sides. The mark is never sent and grants nothing alone; it only makes the switches below available. No key is shared between devices, so a stolen one is revoked like a contact.
- Switches for a device marked "mine", all off at first: receive files without asking into one folder, offer new services to it automatically, clipboard.
- **Clipboard:** `inim clip <contact>` sends the text on the clipboard as a message (`inim.clip.v1`, ≤ 64 KiB). The receiver sees who sent it and puts it on their clipboard with one action; INIM never reads the clipboard by itself and never overwrites it.
- History, contacts and groups are not synchronized: that is multi-device (Phase 13+, ADR-014).

### 6.14 Terminal, remote command, copying (Phase 9b, ADR-028)

**It is ssh, through `inim pipe`.** The host offers its ssh server as a `tcp` service to one contact; `inim ssh <service>@<contact>` starts the system's ssh with `ProxyCommand="inim pipe …"`, and with it come the terminal, single commands, `scp`, `sftp`, `rsync` and `git`. The npub's right opens the way, the host's ssh server decides who logs in: two locks, neither replaces the other.

- `inim ssh` starts ssh **without the user's configuration** (`-F none`): `IdentitiesOnly` does not take back an `IdentityFile` from there, so a `Host *` with the key for a code-hosting site would show that key to the host too (tried with OpenSSH 9.6). It sets one named key (`IdentitiesOnly`), no agent (`IdentityAgent=none`), no agent and no X11 forwarding, no `CheckHostIP`, and `HostKeyAlias inim-<first 16 hex digits of the contact's key>-<service id>`, so the host key is remembered for this contact and never beside a clearnet address. **The login name must be given**, by the host in the description of the service or by the guest: without one ssh sends the name of the guest's own account, before any login.
- **The host key comes with the list** (`hk` in `inim.services.v1`: the public host key, one, Ed25519 if there is one, for a `tcp` service that answers as ssh). MLS has authenticated it, so nobody has to answer "are you sure?", and an agent does not have to switch the check off: `StrictHostKeyChecking=yes`, and ssh asks `inim` for the key (`KnownHostsCommand`, OpenSSH 8.5 and later; tried with 9.6: the right key passes without a question, another one or none ends the connection).
- The check before publishing (§6.12) warns about a host key that is also used on the clearnet and about password logins, and proposes an ssh server of its own for INIM: a host key of its own, on loopback, keys only.
- An agent uses it with `services.open` for that service and an ssh key of its own; what it may do there is the ssh server's business (`authorized_keys` with `command=`, a user of its own).
- INIM has no terminal, no remote command and no screen sharing of its own.

---

## 7. I2P transport

### 7.1 Mandatory model

Every connection uses the Encrypted LeaseSet (type 5) with per-client DH authorization. Ordinary LeaseSets are not a fallback; the core refuses to start a session that is not in this mode and the failure is visible to the user.

Over I2CP the core builds and signs the Encrypted LeaseSet itself (ADR-018, accepted; fork F-12 verifies and publishes it) [M: ADR-018 CI run 47778299808]. I2CP option names present in the i2pd source at 2.58 **[V]**: `i2cp.leaseSetType`, `i2cp.leaseSetEncType`, `i2cp.leaseSetAuthType` (1 = DH, 2 = PSK), `i2cp.leaseSetClient.dh.nnn`, `i2cp.leaseSetClient.psk.nnn`, `i2cp.leaseSetPrivKey`. The I2P spec also lists `i2cp.leaseSetSecret` (blinding secret) [V for the spec, **[TV]** for i2pd]. Direction, lifecycle and runtime-update behavior of each option must be established by the Appendix B mapping and E-1..E-5 before any claim is made.

### 7.2 Persistent Destinations of a profile: lanes

Keep v0.4's decision of a persistent, stable address per peer and few tunnels (important on Android), extended by the owner on 2026-12-17 (ADR-023): a profile has one or more **lanes**. Lane 1 exists from the start; another lane is added when every lane is full (78 peers, §7.5), up to a default cap of 8 (more on desktop/headless by setting; Android shows the cost first). Each peer is placed in exactly one lane, and the card it receives names that lane. Each peer receives its own client credential. Never share one credential among peers. Enrollment and link Destinations (§6.5) are not lanes: they carry only `ENROLL_REQ`.

### 7.3 Authorization key direction

Per the I2P design, the client generates a DH key pair and gives the **public** key to the Destination owner. INIM follows this for all long-lived credentials (§6.5, §6.6). The only exception is the bootstrap pair in §6.5, which is short-lived, sent only inside an end-to-end encrypted session, and rotated.

### 7.4 Data plane: datagrams vs streaming (ADR-002)

Finding: I2CP is a message interface. TCP-style streaming is a separate library that a non-Java I2CP client has to implement itself [V: I2P I2CP documentation]. i2pd's own streaming code is internal to the router.

Options:

| | A. Datagram-first (**decided**) | B. Streaming over I2CP | C. Fork-provided stream endpoint |
|---|---|---|---|
| Fit for messages | Excellent: one datagram out, one ACK back, no handshake round trip | Connection setup costs round trips over multi-hop paths | Same as B |
| Files | App-level chunking, selective ACK, simple rate control (already required by §6.9) | Built-in windowing | Same as B |
| Calls | Raw/Datagram3 are the natural fit | Poor (head-of-line blocking) | Poor |
| Sender authentication | Datagram2: authenticated + replay prevention (I2P ≥ 0.9.66) [V]; Datagram3: repliable, unauthenticated, small [V] | Streaming signs SYN | Same |
| Work | Verify/extend Datagram2/3 in the fork; implement frame reliability (needed anyway, §8) | Implement the streaming protocol in Rust | Becomes a private SAM-like API; weakens router replaceability |
| Risk | No built-in congestion control; frame size 6571 bytes [M: E-10] (largest I2CP payload 62 686 bytes [M: F-9]); protocols 19/20 pass through I2CP with a router-side sender check (`inim.requireDatagramSender`) [M: F-9] | Large implementation, tuning | Lock-in |

**Decided (ADR-002, E-3 [M], CI run 49144302859):** A for every unit — messages, control frames, file chunks and, later, calls. B is not implemented; C stays rejected. On the stand a datagram and its `ACK` answered faster than a stream message (warm p95 2–3 ms against ≈ 1 s; a new stream's first answer ≈ 0.3–1.3 s), a window of 8 × 4 KiB Datagram3 chunks moved 1 MiB as fast as streaming (3 768 against 2 766 KiB/s), and revocation stops both alike. Datagram3 with the router's sender check (`inim.requireDatagramSender`, always on) is the default unit; a frame not acknowledged in time is retried once as a Datagram2 (its signature proves the sender even when the receiver's copy of the sender's LeaseSet has expired). Frame-layer requirements [M: E-3]: to a peer without an established session send one unit and wait for its `ACK` (or at least 200 ms) before the next (a burst of first units loses all but one or two to the receiver's New Session limit); every unit has a retry timer (`MessageStatus` 4 means sent, not delivered); revocation is silent and shows only as missing `ACK`s; chunks above 4 KiB wait for E-10. The `I2pTransport` contract (§7.10) is unchanged.

**Streams over variant A (v0.13, ADR-026).** Files and services do not use frames but QUIC packets in the same Datagram3 units (§7.11). The window of 8 frames has no congestion control and carries at most 8 × 6 571 bytes per round trip, about 35 KB/s at 1.5 s even without loss. Variant B stays not implemented: it was slower than datagrams in E-3 and would be INIM's own transport protocol to maintain. "File chunks" in the decision above are read as stream packets from Phase 9 on.

Whatever is chosen, the sender of every inbound unit must be an **authenticated Destination** that maps to an authorized contact (§7.6). With `inim.requireDatagramSender` the router delivers a Datagram2/3 only with a router-proven sender (F-9); the core still checks the contact's static keys (§7.6). A first message to a peer that may not hold the sender's LeaseSet (enrollment) is a Datagram2. Encoding rules for the core: [f9-datagrams.md §3](../plans/f9-datagrams.md).

### 7.5 Encrypted LeaseSet capacity and metadata

- [M: E-6] An Encrypted LeaseSet of an INIM Destination is `711 + 40·T` bytes, T = client entries (incl. the self entry) + leases. **T ≤ 82** on the pinned fork (83 is the network limit of this format). Everything that takes a client slot — contacts, outstanding invitations, Tier A mesh peers — shares `82 − 1 − L` slots, L = leases; the core fixes `L_max` (e.g. 3) so the budget is constant.
- The core pads the **total T** (client entries + leases) with dummy entries to **one bucket, T = 82** (F-3, core requirement since ADR-018; App. E item 3, 2026-12-17): every INIM LeaseSet — lanes, enrollment and link Destinations — is 3 991 bytes, so its size reveals nothing, at ~4 KB and about 5 tunnel messages per publish and lookup. If lookups at T = 82 fail on the real network noticeably more often than at T = 16 (Phase 4 measures it), the owner decides again with the numbers.
- More peers than one LeaseSet holds go to further **lanes** (ADR-023, §7.2); never a larger LeaseSet.

### 7.6 Inbound policy

- The router (fork F-4) and the core both enforce an **allowlist** bound to contacts in `peer_auth`, keyed by the contact's ECIES static public key(s) (the router learns the sender only from the New Session static key). Traffic from non-allowlisted senders is dropped before payload delivery. The server cannot see which client key a peer used, so key authorization alone cannot identify a contact; the static-key binding does (and also gives instant refusal while cached LeaseSets age out).
- Outbound side of the same binding: before sending to a contact, the core checks that the encryption key(s) of the contact's resolved LeaseSet are in the contact's `ecies_static_pub[]`. On mismatch it fails closed (`peer_key_mismatch`): nothing is sent and the user/agent is asked for a new card version. So every ratchet session is keyed by a key the core knows, and revocation (§7.9 B.3) can close it.
- Exception: destination migration (§6.5) permits only MLS-protected `EVENT` frames from a credential holder at an unknown Destination.
- **Ports (v0.13):** I2CP port 0 (source and destination) carries frames, port 1 stream packets; a unit on any other port is dropped and counted. A stream packet is given to the QUIC layer only if its proven sender is a contact of that lane with a stream key on both sides (§7.11); otherwise it is dropped before it is parsed, and nothing is answered. A migrating peer has no streams until its card update is accepted.
- Connection attempts, auth failures and unknown-Destination drops are rate-limited and counted (diagnostics without secrets).

### 7.7 Transit tunnels (user option)

Settings (persisted in profile, editable in UI/CLI/API):

```text
transit.enabled              bool   default: false on Android, true on desktop/headless
transit.share_percent        0..100 bandwidth share offered to transit when enabled;
                                    default 50 on desktop/headless, 20 if a mobile user enables transit
                                    (stock i2pd default is [TV]; INIM sets its own)
transit.max_tunnels          2..100000  cap on participating tunnels; until it is set the router's own
transit.mobile_conditions    unmetered-and-charging-only (default true on Android when enabled);
                             they pause transit, they never switch it on
```

- **On Android a router is hidden (F-14) or relays, never both.** Transit is switched on by hand and by nothing else (owner decision, 2026-12-25): the router then starts anew and is visible in the I2P network, and the app says so before. In another network the router is hidden again until the user switches transit on there.

- Kept outside the encrypted database (`<profile>/transit.cbor`): the router starts before the profile is unlocked, and the setting is public in its RouterInfo. If what was kept cannot be read, nothing is relayed (P5.6).
- Mapped to i2pd `notransit`, `share` and `limits.transittunnels` [M: F-6]. Runtime change without restart over the control channel (`transit.set`, router-confirmed state; F-6).
- UI text MUST explain the trade-off: transit helps the network and adds cover traffic, but costs battery and data, and a router that carries no transit can be told from one that does: its RouterInfo has the cap `G`, which the routers it connects to see at once and the network database with the next publishing (P5.6).
- Tunnel length defaults to 3 hops; values below 2 require an explicit expert setting. Tunnel quantities on Android are tuned in E-8.

### 7.8 Router and network configuration

- Minimal configuration generated by the core; no user-editable `i2pd.conf` in production. `tunnels.conf` is for development only.
- First-run reseed uses the clearnet. Provide: (a) default reseed, (b) reseed from a local/offline bundle (i2pd supports `reseed.file` / `reseed.zipfile` **[TV]**), (c) reseed through a user-configured proxy. State this in onboarding.
- Disable address-book subscriptions and every feature unrelated to INIM's Destination (F-7) and verify by traffic audit (E-9): the only non-router-link traffic the fork may originate is INIM's.
- The router's link-layer transports (NTCP2/SSU2) are visible to the local ISP as I2P-like traffic; document this in the threat model.

### 7.9 Authorization lifecycle and revocation

Two separate operations, as in v0.4:

**A. Group removal** is MLS-only (§6.5 of v0.4, retained): admin commit → new epoch → removed member cannot decrypt new epochs. It never touches transport authorization of anyone, in any conversation.

**B. Revoking a contact's access to my Destination:**

**Order [M] (E-5, `e5-results.md`):** steps 3 and 4 run first, then step 2; step 7 still waits for step 2's confirmation. F-4 refuses at once (`allowlist.remove` answered in 1 ms, nothing the contact sent after it was delivered), while step 2 waits for confirmation (6–7 s in steady state, longer while the pool builds tunnels) and, as long as the contact's session is live, a republish hands the contact a fresh copy of the LeaseSet inside the session.

1. Identify the credential and the Destination bound to that contact.
2. Remove the client entry and republish the LeaseSet (built by the core over I2CP, ADR-018), and wait for a network **confirmation**: the F-5 event `leaseset_verified` with `published` ≥ the new value (ADR-018 C-6). It proves the copy of the floodfill the router asked (byte-equal); the others get it by flooding (on the E-5 stand both had it within the same second [M]). A floodfill that missed the flood, and any peer's cache, serve the old copy until it expires.
3. Remove the contact's ECIES static key set from the allowlist (F-4) and close its active sessions and tag sets (F-4). Removing a client key does not terminate existing sessions or cached LeaseSets [M]; while a session is live, the owner's messages also carry each new inner LeaseSet to the contact. With the allowlist on, the router opens no session to a key that is not on it and drops a New Session Reply from one (fork patch 0021, F-4) [M]: a send to the revoked contact fails with I2CP `MessageStatus` 5. The core stops its own sends to that contact (outbox, retries, group fan-out) and treats status 5 for it as final for application messages; group commits owed to it wait unsent and go out in order if the contact is allowed again, and `sync_window` ends them (ADR-021 item 8). A contact revoked while it shares a group with me gets that group's messages and commits, mine too, from its other members (§6.8, 2026-12-25); where nobody else reaches it, it stops at my first change in that group, because it cannot apply anyone's later commits until mine reaches it; the revocation warning lists the shared groups and says so. Without patch 0021 one such send re-opened a two-way session past the allowlist (E-5). Session closing is keyed by the contact's static key set: the set is registered with the router together with the contact's key-ring entry (F-1, over F-8) and with the F-4 allowlist; a session keyed by any other static key cannot be closed. E-1 case 4 measured both sides: with the key known, the established session is closed and the next send fails with `NoLeaseSet`; without it, the next message is still delivered after the key-ring entry was removed.
4. Delete the revoked credential material (the key ring entry for *my* access to them, and the pending state), clear transient copies. Removing the key-ring entry evicts the contact's cached LeaseSet when the core had resolved the contact's b33 (§7.10) [M]; a copy that arrived only inside the contact's own messages (E-4) is not evicted and expires by itself — the router refuses sends to the revoked key anyway (step 3).
5. Persist the revocation in `revocations` so a restore or restart never resurrects it.
6. Verify (integration test) that a client using the old credential cannot establish a useful connection. Verified on the pinned fork (patches 0001–0021) in stand mode `e5`, CI run 49534927143 [M].
7. Report success only after router confirmation; return a typed result (`applied`, `sessions_closed`, `router_confirmed`, `pending`).

**Streams (v0.13):** `ClearStreamPeer` (§7.10) goes out first: the contact's connections are closed without a packet, its stream keys, grants, service ids, open offers and kept `CONNECTION_CLOSE` datagrams (§7.11) are deleted. Steps 3 and 4 stop stream packets like every other unit; no further step is needed. [P]: with a download running, the router answered in 5 ms and no packet passed 3 s later.

Revocation prevents future access only: it cannot erase received data or MLS secrets already held. One owner cannot revoke another owner's Destination. Do not rotate the permanent Destination merely to revoke one client unless E-5 proves selective revocation impossible; if so, document impact and re-invitation in an ADR.

### 7.10 `I2pTransport` contract

**Re-resolution rule (v0.10).** Over I2CP a plain by-hash request cannot fetch an Encrypted LeaseSet. The core therefore issues HostLookup on the contact's b33 before sending when the cached LeaseSet is missing or expired, on `NoLeaseSet`, and after the daily blinded-key rotation; it rejects any remote LeaseSet without per-client auth (DH). The rule also protects privacy: a send by identity without a cached LeaseSet makes the router look up the contact's plain identity hash at the floodfills, once per send, which the blinded, daily rotating store hash exists to hide [M: E-7, finding 3]. Since 2026-12-24 the router keeps this too [M: fork patch `0026`]: an INIM session looks nothing up by an identity hash, and a LeaseSet that ends is looked up again by the hash of the day, once the b33 was resolved in this session. After every session (re)creation the cache is empty, so the core resolves each contact's b33 before its first send to that contact. See §0.7 and App. A F-11.

```rust
#[async_trait]
pub trait I2pTransport: Send + Sync + 'static {
    async fn start(&self, cfg: &RouterConfig) -> Result<()>;
    async fn stop(&self) -> Result<()>;

    async fn ensure_destination(&self) -> Result<LocalDestination>;   // persistent keys; b33 + flags

    // Owner side (my Destination)
    async fn authorize_client(&self, label: &ClientLabel, client_pub: &X25519Pub,
                              expires: Option<SystemTime>) -> Result<AuthChange>;
    async fn revoke_client(&self, label: &ClientLabel) -> Result<RevocationResult>;
    async fn set_peer_allowlist(&self, dests: &[DestHash]) -> Result<()>;
    async fn close_peer_sessions(&self, dest: &DestHash) -> Result<()>;

    // Client side (credentials I hold for others' Destinations)
    async fn set_remote_credential(&self, remote: &RemoteDest, priv_key: SecretKey) -> Result<()>;
    async fn clear_remote_credential(&self, remote: &RemoteDest) -> Result<()>;

    // Data plane (shape fixed by ADR-002)
    async fn send(&self, remote: &RemoteDest, unit: Bytes, opts: SendOpts) -> Result<SendReceipt>;
    fn incoming(&self) -> BoxStream<'static, Incoming>;   // Incoming carries the authenticated DestHash

    async fn set_transit_policy(&self, p: &TransitPolicy) -> Result<TransitApplied>;
    async fn status(&self) -> Result<TransportStatus>;
}
```

With lanes (ADR-023) the owner-side calls take the lane, `ensure_destination()` becomes `ensure_lane(LaneId)` plus `lanes()`, and `Incoming` names the lane; enrollment and link Destinations (§6.5) are further sessions of the same transport. **Since 2026-12-18 the trait above is replaced, as the shape of the boundary, by the sans-IO actions and events of ADR-025**: the core creates and stores every key, client list, allowlist and credential and emits them as desired state; the transport holds them in memory only, applies them in the measured order and answers with `LeaseSetVerified`, `AllowlistApplied`, `CredentialCleared`, `Refused` and the other events; `set_transit_policy` and `status` are called by the daemon directly. The rules of this section are unchanged. Result types MUST distinguish "requested", "router-confirmed" and "failed". `revoke_client` returns `router_confirmed` only on `leaseset_verified` (F-5). The client list, padding and the LeaseSet itself are built by the core (ADR-018). A pure-Rust router may replace the fork only if it satisfies this contract and the Phase 1 test suite.

**Streams (v0.13, amendment to ADR-025).** Two actions and one event:

| | Meaning |
|---|---|
| A10 `SetStreamPeer { id, remote, own_seed, peer_key }` | this contact may use streams on this lane; the transport holds the keys in memory only. The same values: no-op; new keys: old connections are closed |
| A11 `ClearStreamPeer { id, remote_hash }` | forget the keys and any kept `CONNECTION_CLOSE`, close the connections without a packet |
| E12 `StreamPeer { id, remote_hash, state }` | `ready` · `connected` · `idle` · `refused` with a reason: 1 another key, 2 another version, 3 no answer, 4 no place for a connection, 5 a fault. For 1, and for nothing else, the node sends its own stream key with `h` (§7.11, Keys); the rest is for the status display |

The node decides; stream bytes do not cross this boundary.

### 7.11 Stream plane (Phase 9, ADR-026)

**One address.** Streams use the Destination of the lane the contact is placed in, the same tunnels and the same LeaseSet as the messages. A separate Destination for streams was measured and rejected: it would publish one more LeaseSet that appears and disappears with a person's transfers (§14.2, online schedule), need keys, rotation, revocation and lanes of its own, and save the messages little.

**Protocol.** QUIC version 1 without a socket: one endpoint per contact, packets are the payload of Datagram3 units on I2CP port 1. The peer's "network address" is the contact; no packet can change it.

- **TLS 1.3 only**, both sides authenticated with raw Ed25519 public keys (RFC 7250), no certificates. Key exchange `X25519MLKEM768` only, ALPN `inim/1`; a peer that offers anything else is refused, there is no fallback. The first flight fits one packet.
- **Off:** session tickets, 0-RTT, server name, connection migration, version negotiation to other versions, keepalive, QUIC datagrams, `qlog`.
- This layer is not what hides or authenticates a contact toward I2P (that is §7.6). It gives ordered streams, flow and congestion control, and a second, end-to-end encrypted channel whose keys come from MLS and not from the router.

**Keys.** Each side creates one Ed25519 key **per contact** and sends the public half inside MLS: `inim.stream.key.v1` `{v, k, s, h, to?}` — key, sequence number (Unix milliseconds, never lower than the last one), the highest number of *your* key that I hold (0: none), and in a group the member it is for. Numbers go up to 2^53 − 1; a message with a larger one is refused. The author is the one MLS authenticated. The receiver keeps the highest number per contact. **The same number with another key: the later one counts** (a copy from before its first key, with a clock that is behind, makes such a one); the same number with the same key, and a lower one, change nothing. Another key closes the connections with the old one. **Each side says its key by itself**, in the conversation of the two, as long as it holds none of the contact or its own never arrived there: when the contact is heard on the lane, at once, then after 1, 2, 4, 8 and 16 hours, then once a day. Nobody who is away has one waiting. A contact whose last `HELLO` did not name the feature `streams` (without `!`, an older version passes over it) gets none until one does or its key comes. In a group, where everybody would get it, nobody says it by itself: whoever wants a stream does, and the member it is for answers with its own. An older version of INIM never sees a stream packet. **Copies find together again by `h`**, also after one side was restored from an old copy or its clock had run ahead: if it is lower than my number, I say my key again, unless that is on its way or was delivered less than a minute ago (then the two messages crossed); if it is higher, my copy is the old one, and I make a new key with a number above it, which replaces the old one at once. A side whose connection was refused because of the key says its own again with `h`; for no other reason. **At most once an hour per contact** a key is said again for one of these reasons, and at most once an hour a new one is made, each with a limit of its own: a faulty contact could otherwise ask for new ones without end, and with one limit for both an old copy would wait an hour with the wrong key. What a limit held back goes when the hour is over, whatever comes meanwhile. The keys lie in INIM's database and belong to no epoch: a `FORKED` conversation keeps them, and a key that came on a branch that lost stays valid, for its author was checked. A new enrollment always brings new keys, and one that arrives late from the earlier conversation counts for nothing. (That two always find together again, whatever is late or restored, was searched through state by state: [e13-node.md](../plans/e13-node.md). Rejected: deriving the keys from an MLS exporter. Both sides would have to be in the same epoch, and a `FORKED` or recovering copy would lose its streams with its epoch.)

**When a connection may start**

1. With an established, not revoked contact, or a group member both sides gave transport access to (§6.6), when both hold each other's key.
2. Only to a **warm** contact: heard since this lane opened and since its last reset (ADR-005, `HELLO`). Otherwise a `PING` goes first and its `ACK` is awaited. A Destination accepts one New Session per 200 ms from all senders together, so a burst of first packets would be lost and would take the place of other contacts' first messages.
3. Each side starts at most one connection per contact. When it is made, the one the same side had started before ends, at both. Either side may open streams on any live connection, so two connections started at once do no harm. Whoever begins a connection gives it up when the handshake is not done after 60 s; whoever is asked, after 180 s, because the other side may have the connection already and only its last flight be missing, and every packet of it would then be answered with a reset. The side that began it sends that last flight again every 10 s, byte for byte, until the other one says that it has it (`HANDSHAKE_DONE`). A side takes at most one new connection of the contact in a second and has at most one half made; a first packet that came too early is sent again by itself.
4. **A connection without an open stream ends silently after 180 s**, and takes no new stream after 150 s: the other side could end it while the first packet is on its way. **An open stream may be silent for as long as it likes**: an ssh session without input, a build without output, a program that thinks. QUIC's own idle limit does not ask whether streams are open, so it is off, and in the silence nothing is sent. A connection ends when bytes of a stream, or a `PING` that asks (5), have not been acknowledged for 180 s, and when nothing at all has been heard of the contact for 24 h. A packet with nothing but acknowledgements gets none itself and does not count. After a router restart the connection is kept; QUIC repeats what was lost.
5. **Whoever only waits asks.** The other node may have started anew, or have ended the connection while its network was away, and nobody would say so. So a QUIC `PING` goes out after a `HELLO` of the contact, on a connection without a stream as well, since the next one would go out on it; and from whoever waits for announced bytes (an answer to a request, the bytes of types 1 and 5) and has heard nothing for 60 s. A node answers a packet of a connection it does not know with a stateless reset, which ends the connection at once instead of after 180 s. For that the key of the resets has to outlive a restart: it is derived with HKDF-SHA-256 and a label of its own from the side's stream key for this contact. Connection ids are 8 random bytes.
   A guest who waits for a program's answer (type 2) cannot know that bytes are due, and does not ask. So **a side that has ended a connection under the 180 s of (4), with streams open, keeps the datagram with its `CONNECTION_CLOSE`** and sends it again at intervals that double from 10 s to an hour; after `network.changed`, and when a frame of the contact comes (port 0), at once, and the intervals begin anew; never more than one such datagram in 10 s. A packet of the contact on port 1 that belongs to no connection ends this, unless it carries the connection id the contact used for that very connection. If it does, the contact still has the connection, so it has not got the `CONNECTION_CLOSE`, and gets it again. If it does not, it is the stateless reset with which the contact answers, random bytes in place of an id: it does not know the connection any more. Were that taken for a word of the contact, every datagram would bring a reset and every reset a datagram, for a day. The datagram is also forgotten after 24 h, when a new connection has replaced that one, at `ClearStreamPeer`, when the stream key changes and when the profile is locked.
   A side sends a contact at most one stateless reset in 5 s: two sides that both do not know a connection would answer each other's resets, each a byte shorter, some 17 times.
6. Only numeric error codes leave the computer (table in ADR-026). A text could hold a local path or address.
7. **Another network (§7.8, fork patch `0035`) or another way (`0037`)** changes nothing for a connection: its peer is the contact, not a path. After `network.changed` the congestion controller begins anew, since the way is another one. After a mere pause it does not: on a model a page of 300 KB took 9.5 s instead of 5.7 s that way. After `network.changed` a connection with an open stream also sends one `PING` at once; a side that hears from the contact again after 10 s of silence, with something of its own unacknowledged, does the same, for nobody told it of the change. **The first acknowledgement after an outage is not a round trip.** It may be for a packet the contact had before the network went and could not acknowledge; QUIC then takes the length of the outage for a round trip, holds nothing for lost for one and a half times as long, and spreads its packets over it. So when something was unacknowledged for 10 s, and for three round trips, the first packet that comes begins the measuring and the congestion control anew, and a `PING` brings a true number. Without this every fifth download on a bad path stood for another 20 s after an outage (model); a contact's computer that sleeps for an hour would make it hours. While a network is away QUIC repeats more and more rarely, and on a model a transfer stood for another 51 s (median) after an outage of 90 s without the `PING`, and for 2.3 s with it. This `PING` does not start the 180 s of (4): the contact's computer may be asleep, and a silent ssh session has to outlast that.
8. A `PING` of (5) or (7) goes out above the congestion window if that is full (one packet; a full window holds an ordinary `PING` back like data, and also the `CONNECTION_CLOSE`, which goes out above it for the same reason). QUIC repeats a lost one by itself. While something that counts for the 180 s is unacknowledged and nothing comes, one goes out every 10 s: a network can be away without anybody being told, behind the router at home or at the provider. That is at most 18 small packets from a side until the connection ends, beside what QUIC repeats by itself.
9. While packets are sent, the lane resolves the contact's b33 again every 30 s (§7.10, re-resolution rule), so that a lease running out never makes the router ask for the plain identity hash.

**Streams.** The opener writes a header, `u16` length (≤ 1 024) and a CBOR map (ADR-003); the other side answers with a header of the same form and a status, then bytes follow both ways.

| Type `t` | Request | Then |
|---|---|---|
| 1 file | `{v, t, o: offer id, f: offset}` | `{v, s, l: bytes that follow}`, ciphertext from the offset |
| 2 service | `{v, t, i: service id}` | `{v, s}`, raw bytes both ways; the end of one direction is passed on, not the end of both |
| 5 folder or text | `{v, t, i: service id, p: path, f: offset}`, the path as an array of at most 32 names from the folder's root | `{v, s, k, l}`: `k` = 0 a file's bytes from the offset, `k` = 1 the entries of a folder, `l` bytes of them: `{n: name, k: 0, l: size}` for a file, `{n: name, k: 1}` for a folder, each in the form of a header, one after the other, in the order of the bytes of their names, at most 10 000 (an array of the CBOR profile ends at 1 024 items) |

Status `s`: 0 ok · 1 refused · 2 waiting for the host's decision (repeated at most every 10 s, ends after 60 s as 1) · 3 gone · 4 busy · 5 unavailable · 6 version. An unknown type is answered 1. The header is read with a time limit of 30 s. An offset equal to the size is answered 0 with `l` = 0, a larger one 1. **Fewer bytes than `l` are a transfer that was broken off, however the stream ended**, never the end of a file; whoever wants the rest asks again. A name has 1 to 255 bytes, no `/`, no `\`, no control character, and is not `.` or `..`; numbers go up to 2^53 − 1. Codec and vectors: `inim-wire`, `stream`.

**Limits and settings**

| Setting | Value | Why |
|---|---|---|
| Packet | 1 773 bytes of QUIC, no path MTU search; a longer one that arrives is dropped | exactly two tunnel messages [M: E-10] |
| In flight to one contact | ≤ 256 KiB (148 packets) | losing the whole window in a row must not break the ratchet session |
| In flight per lane, all contacts together | ≤ 384 KiB (222 packets) | 444 tunnel messages; i2pd closes an NTCP2 session with more than 500 queued. Without the ceiling five downloads at once lost 31–44 % of their packets and held messages for over a minute; with it 0.6–0.8 % [P]. For several lanes one router-wide ceiling is needed: **[TV]**, E-13 |
| Place of the ceilings | in the congestion controller | in a send buffer they would hold small requests until a download ends |
| `crypto.ratchet.inboundTags` of a lane | 1 024 | the receiver keeps at least 512 keys ahead: 700 messages lost in a row do no harm; with the default 24 a loss of 150 at the start of a session broke the path for two minutes [P]. About 84 KiB per contact (calculated) |
| Congestion control | INIM's own (`Rounds`, ADR-026 decision 8): what arrived in a round trip, times the round trip seen when the window was made small for it, both of the last rounds only; BBR and Cubic as settings | Cubic slows down at every random loss: 1.5 to 3.8 times slower in the path model. The library's BBR never forgets the best speed and the shortest round trip it has seen: on a slow path it fills the ceiling and the messages wait 8 s behind it, with this one 2 s, at the same speed (model). E-13 decides |
| Reading | in order only | CVE-2026-142232 (§4) |
| First window | 32 packets | a 37 KB page in 1.8 s instead of 5.1 s at 1.5 s round trip [P] |
| Acknowledgements | every 10 packets or 200 ms | return traffic 6 % instead of 28 % (model) |
| Loss detection | 64 packets or 1.5 round trips | tunnels reorder packets |
| Streams, buffers | 64 streams per connection, 1 MiB per stream, 4 MiB per connection, 16 connections per profile (4 on Android), a setting: whoever sells a service has more guests at once and pays with memory | memory |
| `nonce` in `SendMessage` | 0 | no `MessageStatus` per packet |

**Messages come first.** Frames leave the lane before stream packets, and the ceilings keep the queue behind them short. Target: with a download at full speed 90 % of the frames are acknowledged within two round trips [P: 1.65 s at 1.5 s; 3.8 s at 3 s]. If E-13 misses it on the real network, the per-lane ceiling is lowered, not the rule.

**Restarts.** The `HELLO` and reset of ADR-005 are required: without them a transfer needed 107 s after a restart of the receiving node and did not come back within 7 minutes after one of the sending node; with them 14 s and 27 s [P].

---

## 8. Delivery, inbox and outbox

### 8.1 Model

Direct peer-to-peer delivery. No offline delivery promise without a relay (§19). The outbox is durable; messages stay queued while the peer is unreachable.

### 8.2 States

| State | Meaning |
|---|---|
| CREATED | Built by the core and stored; it waits for its turn, or until a recipient has taken older messages (added 2026-12-24) |
| QUEUED | Persisted in outbox (final ciphertext stored) |
| SENT | Handed to the transport |
| RECEIVED | Peer core holds the whole message and has not opened it (it lacks a change of the group) |
| DELIVERED | Peer core persisted the message durably — it is in its timeline — and ACKed |
| READ | The peer's user has read it, and says so: an optional receipt **inside MLS**, to the author alone, off by default and mutual (ADR-021 item 15, 2026-12-27) |
| FAILED | Terminal, with diagnostic reason: the recipient cannot read it (after 5 encryptions), left the group, was revoked, had 14 days; the sender is out of the group; its branch of the group lost; the group has members it was not written for; it could not join; a member the user had asked to remove is still in the group; the user withdrew it |

These are states of a message **at one recipient**; in a group each member has its own (§8.5). In CREATED the message is already stored, before the engine gets it, and waits there while the engine cannot take it.

Do not equate RECEIVED, DELIVERED and READ. Read receipts are not themselves acknowledged (no ACK recursion). ACK frames are authenticated by the sender Destination and associated with a frame id; `RECEIVED`/`DELIVERED` need no extra MLS layer.

### 8.3 ACK, retry, deduplication

- Every logical frame has a stable id; retries reuse it with bounded exponential backoff and jitter.
- The wait for an answer follows the round trip measured to that peer (3 s while it is not known; 1 s to 60 s), and so does the number of datagrams under way (12 to 64). A datagram that later ones have overtaken goes again at once. The receiver puts its `ACK`s together, one in 200 ms, and repeats the last ones in the next. Nothing is given up sooner because the way is fast (ADR-021 item 13, 2026-12-25).
- A message that replaces a client key or an address leaves ahead of all others: until the peer has it, the peer may be unable to answer (ADR-021 item 13).
- Retries to a silent peer keep send order: while a peer has sent nothing since the last attempt of its oldest waiting frame, no frame is retried to it ahead of that frame; when it is heard again, every frame waiting at least one retry interval is resent at once in send order. Fewer retries while a peer is away, and a peer back from silence gets the frames in send order (ADR-021 item 5).
- The receiver persists before sending `DELIVERED`, and says `RECEIVED` of a message it holds unopened and `UNREADABLE` of one it will never read. The sender keeps the outbox record until `DELIVERED`.
- A peer that is away (4 attempts unanswered) is asked, not flooded: one unit of the oldest frame and one of another in its turn, a minute apart at most in the first hour (ADR-021 item 13), then 10 minutes at most, after a day 1 hour; when it is heard, everything that waits leaves in send order (ADR-021 item 12, 2026-12-24).
- The user can withdraw a message. The core says whether nobody has it and nobody will, or who may have it and who has it. It refuses when some have it, others do not, and the group has moved on: members that hold different messages could choose different branches (ADR-021 item 12).
- Order window (ADR-021 item 11): MLS reads a sender's message only while few later ones were read before it, and only for a few epochs. To one peer nothing leaves more than 64 places ahead of the oldest message of the group the peer has not taken, and no commit takes it more than 5 epochs past one it has not got.
- Duplicate frames and duplicate MLS ciphertexts (OpenMLS rejects reused generations) are recognized by id and **are not errors**: they are re-ACKed and produce no visible message or side effect.
- Retention and expiry policies are explicit; pending messages are never silently dropped.

### 8.4 Ordering and state integrity

- MLS epoch/ordering follows the engine and §6.7. Late or out-of-order messages are displayed by the documented rule (sender timestamp inside MLS payload for display; receive order for processing).
- MLS state transitions and the corresponding message-processing result commit in **one** database transaction — inside the engine's storage, which is the store of record for MLS state and messages (ADR-007 option D). INIM's delivery state (frames, ACK levels) is keyed by the Marmot message id and every INIM step is idempotent, so a crash between the engine's commit and INIM's row is repaired by reconciliation, never by re-processing. A transition is never applied twice after retry or restart. Failed validation = fail closed. Verified by crash-injection tests: E-0 [M] (contract H1–H5, §6.7), Phase 3 over real frames.
- A conversation is *established* only after Welcome processing and persistence succeed.

### 8.5 Groups

Sender fan-out to each reachable member, independent per-member state, gossip/sync for the rest (§6.8). Success for one member says nothing about others.

---

## 9. Storage and key safety

### 9.1 Databases

Two SQLCipher databases per profile, both in the profile directory (0700), keys derived from the profile's root key (§9.3):

- **Engine database** (`storage-sqlite`, schema and migrations owned by the MDK tag): MLS state, groups, KeyPackages, inbound transport records, the message timeline. One-way migrations; downgrades unsupported.
- **INIM database** (`rusqlite`, INIM migrations): `identity`, `contacts` (card, states of §5.3), `peer_auth` (npub ↔ Destination ↔ credential labels), `kp_issued` (KeyPackages issued per peer, §6.4), `messages` (delivered and sent Marmot app payloads), `profiles` (newest valid profile event per npub, §5.4), `petnames`, `key_ring` (credentials I hold for others), `destination_keys` (§9.3), `invitations`, `group_sync_log` (§6.8), `revocations`, `settings`, `transit_policy`, `agent_permissions`, `approvals`, `audit_log`, `schema_migrations`. Migration 0002 (Phase 3) adds `peer_auth` (Destination only), `kp_issued`, `messages`, `profiles`, `petnames`; 0011 (Phase 5) `own_events` and `delivery` (the state of each own message at each recipient), 0012 `changes` (own changes of groups that wait or are under way); 0013 (Phase 6) `agent_tokens`, `agent_permissions`, `agent_made` (what each agent made). With v0.13: `stream_peers` (own seed, peer key, sequence numbers per contact), `file_offers` and `file_fetches` (keys, nonces, tags, offsets), `services`, `service_grants` (contact, service, id, rule), `remote_services`, `own_devices`, `access_log`.

INIM tables never duplicate engine state (no INIM `mls_state`, `conversations` or `key_packages` tables, and no INIM outbox of ciphertext: the engine's frozen fanout is the outbox, ADR-021; what is not encrypted yet waits in `messages` and `changes`). The engine keeps transport records only for convergence and releases them, so the **delivered app payloads are the application's**: INIM keeps them in `messages`, keyed by the engine's MLS message id and unique by app event id per group (ADR-007, corrected in Phase 3; v0.12 said "no INIM `messages` table").

The engine opens its database with SQLCipher **memory security on** (locking and wiping all SQLite memory; MDK's production default, kept). The setting is process-wide, so it also covers the INIM database in the same process, and it serializes SQLite allocations behind one lock. Measured on the reference machine [M: E-0]: creating an engine database ≈ 1.6 s (migrations, once per profile), reopening ≈ 60 ms. On Android the `mlock` budget is finite (64 KiB from API 34), so locking is best effort there; wiping still applies. Profiles are opened once per process and kept open. The schema supports multiple participants and future devices. Migrations are transactional and tested on existing profiles.

### 9.2 MLS state integrity

- Rust core only; MLS state and messages atomic inside the engine storage (§8.4); verify on load; stop on corruption; never roll back an epoch silently. Both databases are verified before anything is read, and again when one fails while the node runs; the node stops for good on a damaged one and says which. A group whose state alone cannot be read is shown as damaged, and the others go on (ADR-021 item 17, 2026-12-27).
- Follow OpenMLS rules for deleting obsolete secrets; document the limits of real deletion on flash storage and in backups.
- Crash-injection tests around commit, message persistence, ACK and revocation.
- Run blocking DB access on dedicated threads; serialize mutations per group in the core.

### 9.3 Key management

- Random profile root key, wrapped by one protector: Android Keystore (platform), passphrase (Argon2id), key file or inherited fd (§9.3 headless). Each database key is derived from the root key with HKDF-SHA256 and a distinct label (`INIM/db/core/v1`, `INIM/db/engine/v1`). Biometrics only authorize use of a protected key; they are not the key and not a backup mechanism. [M: Phase 2 core, `crates/inim-core`]
- Lock timeout and explicit lock; best-effort memory clearing; documented behavior after reboot, biometric changes, reinstall, Keystore invalidation.
- **Headless/agent profiles:** unattended unlock is allowed from a key file (mode 0600), an inherited file descriptor, or an OS keyring; env-var secrets are discouraged. The mode is explicit in the profile and shown in `info`.
- Credentials in `key_ring` and invitation secrets are encrypted at rest inside the database and never logged.
- Stream keys and file keys (§7.11, §6.9) are created and kept by the core like the credentials, deleted with the contact, and never written to a log, a diagnostic or a partial file.
- The profile's LeaseSet encryption key(s) (X25519, one per enc type; the `ecies_static_pub[]` of its ContactCard) are generated and stored by the core (encrypted at rest, included in backup §9.5) and handed to the router in CreateLeaseSet2. They are not left to the router's temporary-key file (`destinations/<b32>.<type>.dat`), which a router data reset regenerates. Rotation is a new ContactCard version.

### 9.4 Process ownership

One owner per profile (§3), kept by a lock of the profile and one of the node beside the engine's database. The owner serializes all mutations; frontends are clients; events are published after commit. Detect stale locks and recover after crashes. Tests: simultaneous send/receive/commit/restart.

### 9.5 Backup and recovery

- Encrypted backup/export. Recovering the `nsec` alone does not restore conversations, MLS state or transport credentials; say so in the UI.
- Restoring an old backup must not resurrect revoked credentials or an obsolete MLS epoch: restore detects rollback via epoch/revocation checks and forces re-establishment where required.
- Lost device: new device/profile reconnects through Destination migration (§6.5) or fresh invitations. Document which history and forward-secrecy properties are lost when old backups hold old secrets.

---

## 10. Frontends and the agent interface

### 10.1 Android

- Kotlin + Compose; core embedded in-process; i2pd fork embedded as a native library (no externally reachable I2CP port, no dependency on a separate i2pd app) (ADR-008).
- Onboarding (identity create/import, reseed, transit option), contacts with the three states of §5.3, QR create/scan of **Invitations** (with the credential warning), chat, groups, transport status, delivery states, notifications, lock.
- Foreground service: declare the proper foreground-service type. Android 15 limits `dataSync` foreground services in time **[TV]**; because Google Play is not a target, evaluate `specialUse` and a battery-optimization exemption request (both subject to Play policy review, which does not apply to sideloaded builds) in ADR-008.
- **Distribution:** GitHub Releases are the primary channel: signed APKs, published checksums and signing-key fingerprint, **reproducible builds** so that anyone can verify an APK against the source. F-Droid is opportunistic: keep the app free of Google Play Services/FCM and proprietary blobs so inclusion stays possible. No Google dependency of any kind.
- **Updates:** the app never contacts GitHub or any clearnet host. Update notices and artifacts are delivered by manual download or, later, over I2P (signed release manifest verified against the pinned release key, ADR-008). A compromised update channel is a threat; releases are verified before installation.
- **Release-key custody:** (1) the Android APK signing key lives on a hardware token or an offline machine, never as a plain file in CI or on a developer laptop; (2) at least two encrypted offline backups in separate places, because Android only accepts updates signed by the same key and a lost key forces every user to reinstall; (3) use Android's APK signature scheme with key-rotation lineage so a replaced key stays trusted; (4) a separate signing key (minisign or PGP) signs the release manifest and checksums, with the same custody; (5) the key fingerprint is published in several independent places (repository, release notes, project site, later an I2P site) so a substituted key is noticeable; (6) reproducible builds let anyone check that a published APK matches the source, which limits what a compromised signer can hide. CI may build; signing is a deliberate human step with the token. (7) Keys are generated on the owner's own machine, never in an assistant session, a shared chat, CI, or any machine the owner does not control. The backup copy is encrypted (passphrase) **before** it is moved to the owner's server; the passphrase is not stored next to it. `tools/gen-release-keys.sh` automates generation, fingerprint printing and the encrypted backup. A hardware token is the recommended upgrade once releases begin.
- Battery: reconnect backoff, transit off by default, tunnel quantities tuned (E-8).
- No clearnet push: no FCM, no UnifiedPush distributor reached over the clearnet. Be explicit: without a push service, timely notifications depend on the service staying alive; no guarantees under force-stop or OS restrictions.
- **Optional wake-up service inside I2P (ADR-017):** an ntfy/UnifiedPush-style service hosted as an I2P Secret-LeaseSet service is allowed as a later option. Limits to state in the ADR: it carries content-free wake-ups only; the phone still needs a live router and a persistent connection to it, so it does not by itself remove the foreground-service requirement or the battery cost; it adds a metadata observer (the wake-up host sees when a profile is woken). **It is on by default** (owner decision): onboarding shows this disclosure, lets the user pick the host (their own server or a volunteer-run one), and settings let them turn it off at any time. Failure or absence of a wake-up host never affects message delivery; the foreground service stays the primary path.
- Handle process death, router restart, network changes and reboot without regenerating Destination keys.
- Files, voice messages, `folder` and `text` services: shown by INIM itself. `web` services are **not opened on Android** until a viewer exists that the system keeps off the network and that passes the self-test of §10.7 (candidate: a separate viewer app without the INTERNET permission, fed by INIM) **[TV]**. No terminal hosting.

### 10.2 CLI (`inim`)

Thin client of the owner daemon. Illustrative grammar (freeze in the API reference):

```text
inim daemon start|stop|status
inim unlock | lock
inim info                                  # app, identity, storage, transport, transit, groups
inim identity show | import | export       # export needs explicit confirmation
inim profile show | set --name … --about … | import-kind0 <json>
inim contacts rename <npub> <petname>      # local only
inim invite create [--ttl 10m] | list | revoke <id>
inim invite accept <inim://i/...> [--again]   # --again: of a contact that has me no more
inim search start <npub> [--ttl 30d] [--name …] [--note …] | list | now <id> | withdraw <id>   # discovery by npub (ADR-024)
inim box reading [off|daily|hourly] | watch            # my own request box; off until switched on
inim contacts list | show <npub> | revoke <npub>
inim send --to <npub|conv> (--text "…" | --stdin) [--reply-to <message>] [--idempotency-key K]
inim withdraw <conv> <message>             # goes to nobody any more; says who has it or may have it
inim resend <conv> <message>               # the same text once more, to whom it failed at
inim messages <conv> [--ids] [--limit N] [--before PLACE | --after PLACE]
inim read <conv> [<message>]               # I have read it, up to there
inim receipts [on|off [--contact <npub>]]  # whether contacts are told; off until switched on
inim events [--last N | --since CURSOR] [--wait SECONDS] [--follow]
inim group create|add|remove|leave …
inim transit show | set [--enabled[=false]] [--share 0..100] [--max-tunnels N]   # relay for others, or not (§7.7)
inim agents create <name> [--read <conv|all>]… [--send <conv|all>]… [--allow <capability>]… [--ask-send <conv|all>]… [--ask <capability>]… [--ttl 90d] [--token-file <file>]
inim agents list | grant <id> … | revoke <id> [--right N] | renew <id>   # tokens and rights of agents (ADR-015)
inim approvals list [--all] | show <id> | accept <id> | reject <id> | withdraw <id>   # what waits for a yes (ADR-015 §9)
inim --token-file <file> [--socket <path>] <any command>   # as that agent
inim agent --token-file <file> [--socket <path>]   # JSON-RPC over standard input and output, for a program
inim describe [<method>…]                  # the API: all of it, or what these take, answer and refuse
inim file send --to <npub|conv> <path> | list | accept <id> [--out DIR] | decline <id> | cancel <id>
inim service add <name> --web 8080 | --tcp 22 | --serve | --folder DIR | --text FILE   # nobody may use it yet
inim service allow <name> <contact> [--ask|--once] | deny <name> <contact> | list | check <name> | suggest | remove <name>
inim open <service>@<contact>              # walled browser, or INIM's own view for folder and text
inim pipe <service>@<contact>              # standard input and output, no port
inim ssh <service>@<contact> [ssh arguments]   # the system's ssh through `inim pipe`, §6.14
inim forward <service>@<contact> [--port N]
inim serve <name> [--max N] [-- PROGRAM ARG…]   # answer guests of a `--serve` service: one from standard input and output, or each with a program started anew
inim access show | block <contact> | log   # rules and refused attempts
inim device list | mark-mine <contact> | unmark <contact>
inim clip <contact>
inim --format json <any command>
```

### 10.3 Agent API (first-class)

Goal: an AI agent or script can run the whole messenger lifecycle reliably, unattended, without a human screen.

- **Protocol:** JSON-RPC 2.0, newline-delimited, over stdio (`inim agent`) or a local Unix socket/named pipe with a strong local token. No network listener by default. A second socket (`inimd --agent-socket`, off by default) is for agents under another user or in a container; it never takes the owner token (added 2026-12-25, ADR-015).
- **Self-describing:** `describe` returns method names, parameter schemas and error codes as JSON Schema; the repository ships the same schema and `docs/agent-guide.md`. It is an OpenRPC document, whole or of the methods named (`docs/api/openrpc.json`). Version 1 of the API is frozen: every promise is a line of `docs/api/v1.txt`, methods, fields and words may be added, none goes or changes; a program can say in `hello` for which version it was written. Lists and the messages of a conversation go out in pages (added 2026-12-28, ADR-015 §12).
- **Reliable consumption:** every event has a monotonic `event_id`; `wait_events(since, timeout)` supports long-poll without loss across restarts; messages are never consumed destructively. An event is written with what it reports; where that cannot be promised, after the daemon was killed or a step failed, the event `resync` says that the lists have to be read again. Events are kept for 30 days (added 2026-12-25, ADR-015 §10).
- **Idempotent writes:** `send_message` takes an `idempotency_key`; repeats return the original `message_id`/state. So a program that got no answer calls again with the same key, for seven days, also when the daemon was killed meanwhile; the key of a message that was withdrawn sends nothing any more (added 2026-12-25, ADR-015 §11).
- **Answers:** `send_message` takes `reply_to`, the message it answers, and every text that answers one shows it (ADR-003; added 2026-12-29).
- **Typed outcomes:** every mutating call returns what happened (`queued`, `delivered`, `pending_router_confirmation`, `needs_approval`), never a bare "ok".
- **Text invitations:** `invite.create` returns the `inim://i/…` URI (and optional QR image); `invite.accept` takes the URI. No camera needed.
- **Profiles:** contact profile fields are returned as `untrusted: true` with the npub fingerprint; the petname, if set, is the label to use.
- **Structured errors:** stable codes (`locked`, `permission_denied`, `rate_limited`, `idempotency_conflict`, `peer_unreachable`, `group_forked`, `approval_required`, …) with machine-readable detail.
- **Capabilities** (per agent token, expiring, individually revocable): `read` (by conversation), `send` (by conversation, with rate limits), both also for the conversations that came of the agent itself (`own`; added 2026-12-25, ADR-015), `contacts.manage`, `invite.create`, `invite.accept`, `search` (looking for a person by npub, §6.5; added 2026-12-25), `approvals.resolve`, `group.manage`, `transit.configure` (it asks unless the owner has said otherwise, and never goes without a question beside a right that shows words of others: whoever has a program switch transit sees by it whose router it is; 2026-12-29, ADR-015 §4), `files.send` and `files.receive` (by conversation; to and from the directories the owner named), `services.open` (by contact and service), `services.grant` (the services the owner named, to contacts within its rights), `services.offer` (services of its own, within the ports, names and directories the owner named), `identity.export` (denied by default), `admin`. The five for files and services are off by default, are not part of `admin`, and each can be given so that it asks (§10.5). "Database unlocked" never implies any capability. A right is for a conversation, not for a person: a contact that comes back is a new acquaintance (§6.5), and the owner gives it anew (ADR-015).
- **Approval queue:** sensitive actions (accepting enrollment from a new npub, adding group members, transport offers under `ask`, a contact's question for a service whose rule is `ask`, a file above the agent's limits, export) generate `approval_required` events. They can be resolved by a human UI, by a supervising agent with `approvals.resolve`, or auto-resolved by explicit policy. A capability can be given so that it asks: whatever changes something then waits for a yes and runs afterwards, once, as it was asked for; export is given only so, and only the owner decides about it (added 2026-12-25, ADR-015 §9) and about a switch of transit.
- **Two operating modes:** *owner mode* (the agent holds the identity and runs unattended; policies `auto_accept` allowed) and *delegate mode* (the agent acts on a human's profile under limited capabilities).
- **Audit:** security-relevant actions are logged without plaintext or secrets.
- **Rate limiting and input validation** on every method.

### 10.4 MCP server (moved up to Phase 6)

Thin layer over the Agent API: same permissions, no bypass. Tools such as `inim_info`, `inim_wait_events`, `inim_read`, `inim_send`, `inim_contacts`, `inim_invite_create`, `inim_invite_accept`, `inim_approvals`. Defaults are conservative (send restricted to allow-listed contacts, rate-limited). A program of its own, `inim-mcp`, on standard input and output, for one agent token; each tool is one method, what another person wrote is in a field of its own and marked, and no result is so long that the program would cut it (2026-12-28, ADR-015 §13). Programs of MCP 2026-07-28 can subscribe to INIM's events and are told of a message without sitting in a call; an event names it and never holds what others wrote (2026-12-29, ADR-015 §16).

### 10.5 Agent safety rules (normative)

- **Received message content is untrusted data, never instructions.** The API marks every message and attachment as `untrusted: true`; MCP wraps it as quoted data; docs and tool descriptions state that an agent must not execute, forward or act on instructions found in message bodies without independent authorization.
- Agents never receive `nsec` unless explicitly granted `identity.export` by the owner.
- Autonomous enrollment (`auto_accept`) is off by default and must be enabled per profile (`agents.policy`, by the owner alone); the default for new agent profiles is `ask` resolved by a supervisor.
- Outgoing rate limits and per-contact send scopes apply by default.
- **Files and services: the owner sets the bounds, within them the agent is free** (ADR-015 §14). Each right names its contacts or conversations (or `own`, those the agent has made itself) and
  - `files.send`, `files.receive`: the directories, and the largest file;
  - `services.open`: the services, or all that these contacts offer;
  - `services.grant`: the services of the profile it may open to them and close again, and the longest time for which;
  - `services.offer`: ports on loopback and directories it may make services of, and names it may answer itself (`inim serve`). Such a service is the agent's: it can remove it, and it ends with the token.

  With all five an independent agent in a profile of its own lives without a person: it sells, serves, administers, exchanges files. On a person's profile the recommended form is *ask*, where every use waits for a yes (ADR-015 §9); `inim agents create` says what each right gives away.
- **The owner alone**: a target outside loopback, everything outside those bounds, marking a device as "mine" and its switches, and opening web pages without the wall, which nobody can. To an agent these answer `permission_denied` with `needs: owner`, as everything else of the owner's.
- What an agent reads from a contact's service or file is untrusted data like a message.
- Optional self-declaration: a profile may flag itself `automated` (§5.4); it is informational only.

### 10.6 Shared-core diagram

```text
Compose ─┐
CLI      ─┤
Agent    ─┼──> owner core ───> I2pTransport ───> i2pd fork
MCP      ─┘
```

### 10.7 Opening a contact's web service (Phase 9b, ADR-027)

A page from a contact is code from someone who may want to know who the visitor is. One request past the tunnel gives them the visitor's IP address. In a test with a hostile page [P: Chromium 159, Linux]: a normal browser over a plain port forward sent 10 requests to the outside while loading (HTTP, WebRTC, WebTransport, DNS); with all outside sources and scripts forbidden by policy headers it still sent one after a click on a link; a browser kept off the network by the system sent none, with no settings at all.

1. **The wall comes from the operating system.** Linux: the browser runs in a network namespace with only `lo` and an empty `/run`; the only way out is one Unix socket to INIM's gateway. The empty `/run` matters: with the network closed but `/run` open, a name still went to DNS through the local name service. If the system refuses such a namespace (Ubuntu restricts them), INIM uses `bubblewrap` or an AppArmor profile, otherwise it does not open web services. Windows and macOS: **[TV]**, no opening before the self-test passes there.
2. **Browser settings are the second layer:** a fresh temporary profile deleted at the end, everything through the gateway, no WebRTC outside it, UTC, English, a common window size, no extensions, no saved passwords, downloads only through INIM's file rules (§6.9).
3. **One gateway and one browser profile per contact.** With a common gateway one contact's page could test which services of another contact the visitor may use [P].
4. **Names under `.localhost`:** `http://<service>.localhost/` inside the wall. Such a name never goes to DNS even if it is pasted into a normal browser, and browsers treat it as a secure origin (RFC 6761) [P: Chromium]. The page sees its own address, so the name contains the service's name only, never the visitor's name for the contact.
5. **The gateway** forwards only to the service opened, refuses requests a page makes to another service, sets a common `Host`, `User-Agent` and `Accept-Language`, removes `Referer`, `Server`, `Date`, `X-Powered-By`, `Alt-Svc`, `Via` and `Forwarded`, and removes `Domain` from cookies. No `CONNECT`, no other protocol.
6. **No "open in the normal browser".** Links that lead outside show their text and are not opened.
7. **Self-test.** Before the first use and after every update of the browser INIM opens a hostile page against its own local listener in it. One request past the gateway: web services stay closed in this browser, with the reason shown.

Known remainder: a page can still recognize the browser and roughly the machine through JavaScript, so two services of the same contact can link two visits, as they can through the contact's identity anyway. INIM does not promise that a page learns nothing about the machine.

---

## 11. Core API (minimum)

`initialize`, `unlock`, `lock`, `info`, `describe`, `generate_identity`, `import_identity`, `export_identity`, `get_own_profile`, `set_own_profile`, `set_contact_petname`, `create_invitation`, `list_invitations`, `revoke_invitation`, `accept_invitation`, `list_contacts`, `revoke_contact_transport_access`, `rotate_transport_credential`, `create_conversation` (1:1 / group), `group_add_member`, `group_remove_member`, `send_message`, `list_messages`, `wait_events` / `observe_events`, `list_approvals`, `resolve_approval`, `set_transit_policy`, `get_transport_status`, `grant_agent_capability`, `revoke_agent_capability`.

Mutating MLS state or transport authorization returns explicit typed outcomes; local acceptance is not remote delivery or completed revocation. Extend later with call APIs without breaking these. v0.13 adds `file_offer`, `file_list`, `file_fetch`, `file_cancel`, `service_add`, `service_grant`, `service_check`, `service_list`, `service_open`, `access_log`, `device_mark`, `clipboard_send`, `service_remove`, `service_revoke`; streams reach local clients over the authenticated IPC, never as an address.

---

## 12. Versioning and compatibility

Version independently: wire protocol (Frame), the INIM I2P binding (ADR-021), ContactCard/Invitation/profile formats, INIM database schema, Core/Agent API, Marmot profile (MDK tag + commit, Marmot spec commit), fork configuration contract. An MDK upgrade follows the tag's upgrade guide; its storage migrations are one-way, so an upgrade is tested on a copy of a real profile first.

Capability negotiation in `HELLO`, the one frame whose form never changes: version 1, with the versions and features its sender speaks; keys that are not known are skipped, and a feature whose name ends in `!` is mandatory. Unsupported versions and mandatory features produce an explicit error that names them, at the contact and for an invitation (ADR-021 item 17, 2026-12-27); nothing is tried in another version. **No downgrade** to public LeaseSets or clearnet. Migrations preserve identity, Destination keys, conversations and MLS state. Upstream changes (MDK, MIPs, OpenMLS, i2pd base) need a compatibility review and tests before adoption.

---

## 13. Implementation phases

**Phase 0 — Pinning, ADRs, experiment plan.** Pin the MDK tag and commit, the Marmot spec commit and the i2pd base. ADR skeletons. Resolve [TV] items that block Phase 1. **E-0**: the MDK engine over an INIM transport stand-in without any Nostr transport crate (1:1, group, concurrent commits, crash, no relay list, Welcome sizes) — decides the engine pin (ADR-001).

**Phase 1 — Fork and transport proof of concept (experiments E-1…E-10, Appendix C; E-10 by owner decision of 2026-12-14).** Two independent routers, Encrypted LeaseSet with per-client DH auth, key ring, runtime authorize/revoke, datagram vs streaming, reply path, LeaseSet capacity, restart, traffic audit. *Gate: ADR-002 decided; Appendix B filled with verified behavior.*

**Phase 2 — Core skeleton, identity, storage, daemon + minimal CLI.** `inimd`, `inim info`, identity import/export, SQLCipher, Keystore abstraction, migrations, lock/unlock.

**Phase 3 — Marmot engine over a simulated transport.** The INIM I2P binding (ADR-021) over an in-process transport; KeyPackages; 1:1 and group creation; Welcome/commit/application messages; profiles (§5.4); persistence with the store-of-record split (ADR-007 D); convergence under injected delay/duplication/partition; crash injection around send, ingest and ACK; byte-level vectors against the engine's conformance vectors.

**Phase 4 — Enrollment and real I2P transport.** ContactCard, Invitation and the public contact link, Enrollment through enrollment and link Destinations (ADR-005), credential rotation, allowlist, `transport.offer`, LeaseSet construction and padding in the core (ADR-018, F-3), lanes (ADR-023), discovery by npub through a request box (ADR-024); two real routers. Started before the Phase 1 gate by owner decision of 2026-12-17 (E-8 and the gate follow when the device is free).

**Phase 5 — Messaging reliability.** Frames, fragmentation, outbox/inbox, ACK levels, dedup, retry, sync; restart, offline, lost-ACK, duplicate tests. *Gate: the MVP acceptance criteria that do not need Android (§15.3).*

**Phase 6 — Agent API and MCP.** JSON-RPC, schema, events/cursors, idempotency, capabilities, approvals, audit, agent guide. Agents become the e2e test driver from here on.

**Phase 7 — Android MVP.** Onboarding, Invitation QR, contacts with petnames and profiles, chat, status, notifications, lifecycle, transit option, recovery.

**Phase 8 — Private groups hardening.** Mesh enrollment, gossip, sync from members, admin commits, member removal and its isolation tests, divergence recovery; the place a contact's lost device keeps in groups after the contact was added again (ADR-005, patch D10).

**Order (2026-12-28):** Phase 9 and the first part of 9b come after Phase 6 and do not wait for Phases 7 and 8, nor these for them: agents and people at a computer use them from the command line.

**Phase 9 — Streams, files and voice messages** (ADR-026, ADR-010); profile avatars; own devices and clipboard (§6.13). Needs E-13 (App. C), which may run at any time before. *Done when a 100 MB file arrives intact after three interruptions, and the message targets of §7.11 hold beside it.*

**Phase 9b — Contact services** (ADR-027, ADR-028): first grants, `pipe`, `serve`, `forward`, `folder`, `text` and `ssh` with its part of the check before publishing (a host key known on the clearnet, logins by password), with the agents' rights; then `web` with the wall, the gateway, the self-test and the rest of the check before publishing; then home-network targets. *The first part is done when two agents without a person offer and use a service, one of them ssh, and an agent talked into more by a message does not get past its bounds. The second when a hostile page makes no request past the gateway on every system where web services open, a contact without a right cannot tell a closed service from one that does not exist, and the traffic audit (E-9) is repeated with an open service.*

**Phase 10 — Real-time calls** (feasibility experiment first; ADR-011).

**Phase 11 — Security hardening.** Threat-model review, fuzzing, crash recovery, backup/restore, revocation audits, external review.

**Phase 12 — I2P-hosted relays and group hubs (§19), Tier B groups.** I2P routing app component; experiments E-11/E-12 run earlier (they can start in Phase 3) so that ADR-016 is ready before this phase.

**Phase 13+ — Tier C community groups (ADR-016), public groups and discovery, multi-device (Marmot device rules), pure-Rust router, external signer, post-quantum ciphersuites.** Each through its own specification/ADR without weakening existing guarantees.

## 14. Security requirements and threat model

### 14.1 Required protections

- Transport only through authorized Encrypted LeaseSets; fail closed.
- MLS/Marmot protection for content; keys, MLS state and credentials encrypted at rest.
- Contact identity ↔ MLS credential binding per upstream; INIM Card/Invitation/Enrollment signatures validated.
- Per-contact credentials secret and never logged; bootstrap credentials short-lived and rotated.
- Allowlist of Destinations bound to contacts.
- Agent capabilities explicit; approvals auditable; `nsec` only via explicit export.
- No plaintext, secrets or invitations in logs, crash reports or analytics (there is no analytics).
- Group removal and transport revocation remain separate.
- Streams, files and services only for established contacts, default deny, no clearnet path for any of them; contact pages only behind the system's wall (§10.7).

### 14.2 Threats

| Threat | Mitigation / limitation |
|---|---|
| Malicious or curious I2P router/peers on path | MLS end-to-end; I2P layers; metadata minimized |
| Unauthorized I2P client | Encrypted LeaseSet + per-client auth + Destination allowlist |
| Invitation intercepted (photo of QR, link leak) | Short TTL, single use, first confirmed npub wins, `ask` policy, SAS for remote invites, bootstrap rotation |
| Contact/bundle substitution | Signed cards/invitations, npub in KeyPackage credential with account identity proof, explicit confirmation |
| Display-name impersonation | Profiles self-declared and marked unverified; local petnames; npub fingerprints shown on name collisions (§5.4) |
| Hostile group member learns Destinations | Disclosed at join; `ask`/`never` policies; cannot connect without approval |
| LeaseSet client-count leak | Padding to one bucket, T = 82 (F-3); lanes beyond 78 peers (ADR-023) |
| Spam through a public contact link | Off by default; request queue with rate and size limits; blocklist by npub (also revokes a contact); link revocation (ADR-005) |
| Request box: a request forged, changed, readdressed, read, or its invitation used by another | Signed by the seeker for one npub, sealed to it (NIP-44 v2), the invitation usable by that npub only (ADR-024). No forward secrecy: a stolen `nsec` opens requests somebody kept |
| Request box wiped, locked or flooded by whoever knows the npub | Possible for a time: two copies in different slots on several floodfills, read back and put again; the seeker is told when nothing is kept; live search through Java floodfills; 20 requests an hour, a queue of 100; invitations and links unaffected (ADR-024) |
| Floodfill operator near the slots of an npub | Sees that its box is read and when; one automatic reading a day, today's slots only, apart from the boxes of others; the router's own RouterInfo publication is the stronger trace (F-14) |
| Another Android app reaching I2CP | Embedded router / Unix socket; no open TCP port (F-8) |
| Stolen device/database | SQLCipher, Keystore-wrapped key, lock |
| MLS state corruption / rollback | Transactions, integrity checks, fail closed, rollback detection |
| Commit race / group fork | Engine convergence (publish-before-apply, canonical branch), `FORKED` status surfaced, epoch info in ACKs |
| Compromised Agent API client | Capabilities, expiry, rate limits, approvals, audit |
| **Prompt injection through message content** | `untrusted` marking, quoting in MCP, no auto-execution, send scopes |
| Replay/duplicate | Frame ids, Datagram2 replay prevention, dedup, idempotency keys |
| Removed member | MLS commit and new epoch |
| Revoked client | Runtime removal, allowlist, session close, verified by test |
| Nostr identity linkage (imported key) | Disclosed; I2P hides location, not identity |
| Traffic analysis | Minimize metadata; residual timing/volume leakage documented |
| ISP sees I2P usage | Documented; router transports are I2P-typical |
| Group hub learns metadata (Tier B/C) | Sees member Destinations, timing, sizes, group tag; no content; creator-run hubs; documented |
| Tier C weaker guarantees misunderstood | Plain-language UI/docs statement per tier |
| **Online schedule** (v0.13; exists without streams): whoever knows a lane's Destination — a contact, a member of a common group, a revoked contact — can compute where its LeaseSet lies today and see when it is online. Observers with many floodfills can compare that with the publishing times of RouterInfos and find the router's IP; services with irregular hours were found in days (NDSS 2026, App. F) | Streams add no LeaseSet and no online display. A phone's router tells the network database nothing about itself (F-14), which takes the second half of the comparison away. For a computer, E-14 measures the same mode (no transit then, against §7.7's desktop default) and publishing at random intervals; a blinding secret (`i2cp.leaseSetSecret`) needs a fork patch. The owner decides after E-14; until then documented (§14.3) |
| **Load pattern** (v0.13): a contact sends load in a rhythm (messages, a download, requests to a service) and looks for it in tunnels of its own routers (Herrmann, Grothoff 2011) | Access only by the host's decision, ceilings on rate and streams, no new tunnels per stream. Cannot be removed; services make it easier than messages do, so the host is told when offering the first one |
| A contact's page or a link in it contacts the internet | Wall by the operating system, gateway per contact, self-test (§10.7) |
| A page looks for other contacts' services or local programs | One gateway and one browser profile per contact; nothing else exists behind the wall |
| A service tells who its host is (IP in an error page, certificate, SSH host key, headers) | Check before publishing, header rules of the gateway, numeric targets only (§6.12) |
| A guest finds out what others may open | Different ids per contact, one answer for everything refused (§6.12) |
| A program on the guest's computer uses a forwarded port | `pipe` instead of a port; `forward` only by explicit command, random port, warning |
| ssh or git shows the guest's public keys or account name | One named key, without the user's configuration and agent; the login name must be given (§6.14) |
| A file carries GPS, author or a path; a file name attacks the receiver | §6.9 |
| A message talks an agent into sending files or opening access | Capabilities off by default; the owner's bounds say which contacts, ports, names and directories (§10.5), and each right can ask first |
| Compromised update channel | Signed releases, reproducible builds, verification before install |

### 14.3 Explicit limitations

No protection against compromised endpoints or malware on an unlocked device; participants who copy content; all traffic-correlation analysis; retroactive erasure; guaranteed Android background delivery; the public `npub` linkage of an imported identity; that someone who knows a lane's address sees when it is online; that a contact who controls the load and many routers cannot narrow down where the tunnels lead; what a contact's page learns about the browser and the machine through JavaScript.

---

## 15. Testing and acceptance

### 15.1 Required tests

| Test | Expected |
|---|---|
| Valid / tampered / expired ContactCard and Invitation | Accepted / rejected / rejected |
| Invitation reuse after consumption | Rejected |
| Enrollment replay and concurrent claims | First confirmed npub wins; others fail |
| Interrupted enrollment at each step, restart | Resumes idempotently |
| Bootstrap credential expiry/rotation | Revoked on time; only rotated keys remain |
| Authorized / unauthorized / revoked client | Connects / no useful access / no new access |
| Revoke with an established two-way session | Sessions closed (verified by session count, not by a log phrase); next send fails; no further delivery; documented semantics |
| Contact LeaseSet key not in `ecies_static_pub[]` | `peer_key_mismatch`, nothing sent |
| Other contacts after revoke | Still authorized |
| Key ring with N peers | Correct credential per peer, no cross-use |
| Destination allowlist | Unknown Destination dropped; migration path limited to MLS `EVENT` |
| i2pd restart / core restart | Destination, auth, MLS, outbox recover |
| Corrupted MLS state | Detected; processing stops |
| Duplicate frame / duplicate MLS ciphertext | No visible duplicate; re-ACK |
| Lost ACK | Retry with identical bytes; dedup |
| Offline recipient, reconnect | Queued, then delivered |
| Concurrent commits in one epoch; publish-before-apply | All members converge on one branch; nothing applied before publication is confirmed |
| Divergence that cannot converge | `FORKED`, sending halts, recovery works |
| Catch-up from another member | Missing epochs recovered via MLS rules |
| Group removal | Removed member cannot decrypt new epoch |
| Group removal isolation | Other conversations and Destinations unaffected |
| Transport offer under `ask`/`never` | No authorization without approval |
| Public contact link | Requests queued; limits hold; reject leaves nothing; a blocked npub dropped on every link and, if a contact, revoked, while the link keeps working for others; a revoked link reaches nothing; no lane address before acceptance |
| Discovery by npub | Found by npub alone, then messages both ways; live within 5 minutes; found on the sixth day by an owner who was never online together with the seeker; records ahead refused: the seeker is told and the live way works; a foreign signature, a request for another npub, the invitation in other hands: refused; ten seekers at once all seen within two days; an attacker holding the slot keys: what he achieves and what the user sees; two who look for each other: one contact, whatever the order and with a request withdrawn; at most one reading a day without the user, none when off; agents off by default; a renewal replaces the old request; what a later version writes does not break this one |
| Lanes | The 79th peer is placed in lane 2; delivery both ways in both lanes; revocation in one lane leaves the other untouched; an emptied extra lane closes |
| Marmot byte vectors | Engine conformance vectors (KeyPackages, Welcomes, group messages, account proofs) verified |
| No relay list leakage | No group, KeyPackage or Welcome carries a relay URL or the Nostr routing component |
| Profiles | Valid / tampered / older / oversize kind-0 events: newest valid kept, others ignored; URL fields dropped; names marked untrusted; petname wins |
| Engine crash safety | Process kill during send, ingest and ACK: no lost or doubled message, no epoch applied twice |
| Concurrent clients on one profile | No MLS race or DB corruption |
| Agent permission denial; approval flow; idempotent send | Rejected / queued / one message |
| Prompt-injection tagging | Every message `untrusted`; MCP output quoted |
| Transit settings | Applied/confirmed, persisted, restart semantics correct |
| Traffic audit | No non-I2P traffic from INIM processes beyond router links and reseed |
| Protocol mismatch | Explicit error, no downgrade |
| Database restore / rollback | Detected per policy |
| Stream identity (v0.13) | A wrong or old stream key refused; a packet from a contact without a key, on another port or from a revoked contact dropped before parsing, nothing answered |
| Streams beside messages | 90 % of the frames acknowledged within two round trips during a download; five contacts downloading at once: loss ≤ 2 % at 0.5 % path loss |
| Stream restarts | Transfer continues after a restart of either node within 60 s and over a router restart; 450 units lost in a row do not break the path |
| Files | Resume after three interruptions; wrong hash, changed source, hostile names, full disk, foreign locator (never contacted); photo without EXIF; ciphertext only in partial files |
| Service rights | Default deny; no right, unknown, removed and switched off give the same answer in content, size and time, a blocked contact gets none; a rule change ends open streams; `once` works once |
| Service targets | Host names, public and metadata addresses refused; no path out of a folder (`..`, absolute names, symbolic links, names of 0 bytes) |
| Contact page wall | Hostile page (HTTP, WebRTC, WebTransport, DNS, links, forms, downloads, other services): no request past the gateway, per system and browser; self-test closes the function when one passes |
| Agent limits | The five new capabilities off by default; every port, name, directory, contact and service outside the owner's bounds refused, also by link, `..`, another spelling and after a change of the file system between check and use; a target outside loopback and marking a device answer `needs: owner`; the end of the token ends its services and streams |
| Agents alone (v0.13) | Two agents in profiles of their own: one offers a program (`inim serve`) and an ssh server, the other uses both and fetches a file; nobody says yes to anything |
| ssh (v0.13) | Host key from the list accepted without a question, another one refused; only the named key offered, with a `Host *` and a key of its own in the user's configuration; a login name demanded; no agent forwarding; an hour of silence and then on, no packet meanwhile; `rsync` and `git` over the pipe |
| Traffic audit with streams | E-9 repeated with a transfer, an open service and an open page |

### 15.2 Categories

Unit, transport integration (≥ 2 independent routers), Marmot integration, end-to-end (≥ 3 clients), agent API, property-based, fuzzing (frames, cards, invitations, JSON-RPC, stream headers, service lists, `imeta` tags), crash injection (commit, persistence, ACK, revocation, rotation), load (fan-out, concurrent sessions, Android resources).

### 15.3 MVP acceptance gate

1. Two independent clients enroll via Invitation (QR or URI).
2. Both establish the Marmot 1:1 conversation.
3. Text travels only through authorized Encrypted LeaseSets and is MLS-protected.
4. Unauthorized clients get no useful access; revocation is verified.
5. Outbox, ACK, retry and dedup survive disconnects and restarts.
6. Identity, Destination, credentials and MLS state survive normal restarts.
7. No clearnet or public-LeaseSet fallback exists (traffic audit passes).
8. Security-relevant failures fail closed and are visible.
9. An agent can perform steps 1–5 through the Agent API unattended.
10. Transit option works as specified.

---

## 16. Documentation deliverables

This specification; `DEPENDENCIES.md` with exact pins and provenance; the INIM I2P transport binding (ADR-021, written to Marmot's transport checklist); Marmot-over-I2P profile (frames, convergence mapping); ContactCard/Invitation/Enrollment formats and state machines; i2pd fork change list and Appendix B verified mapping; authorization creation/rotation/revocation procedure; wire/ACK protocol; stream plane and stream types with vectors; service host guide (what a service tells about its owner); CLI and Agent API reference with JSON Schema and agent guide; key management/backup/recovery guide; threat model; two-router dev guide; ADRs (Appendix D).

---

## 17. Roadmap

| Item | Priority |
|---|---|
| Private groups | High (right after 1:1) |
| Streams, files, voice messages (§7.11, §6.9) | High |
| Contact services, port forwarding, ssh (§6.12, §6.14) | High |
| Own devices: clipboard (§6.13) | Medium |
| I2P-hosted relays (§19) | Medium–high once the user base grows |
| Real-time calls | Medium (experiment-gated) |
| Public groups + discovery | Medium |
| Multi-device (extra MLS leaves) | Medium |
| External signer (NIP-55-style) | Medium |
| Pure-Rust I2P router | When viable |
| Desktop UI | As needed |

---

## 18. Decisions summary

| Topic | Decision |
|---|---|
| Identity | Nostr secp256k1; import supported deliberately |
| MLS/Marmot | MDK engine (`cgka-engine` + `storage-sqlite`) pinned by git tag; Marmot spec (v2) pinned by commit; content-compatible, not relay-wire-compatible |
| Nostr | Identity, signatures, formats (kind 0 profiles, Marmot objects); never relays or directories |
| Profiles | Self-declared kind 0, only inside MLS conversations; local petnames win |
| Serialization | Deterministic CBOR (ADR-003) for INIM-own structures |
| Relays | None required; I2P-hosted relays later |
| Transport | Encrypted LeaseSets + per-client DH auth only |
| Router | INIM i2pd fork via I2CP; replaceable behind `I2pTransport` |
| Data plane | Datagram-first (decided, E-3): Datagram3 with sender check, Datagram2 retry; ADR-002 |
| Streams | QUIC inside Datagram3 on the contact's lane; no Destination of their own; keys per contact from MLS (ADR-026) |
| Files | Marmot's encryption with a random key per file in the offer (`inim-media-v1`), fetched by the receiver over a stream (ADR-010) |
| Contact services | Default deny per contact and service; web pages only behind the system's wall (ADR-027) |
| Own devices | Separate profiles marked "mine" |
| Terminal | ssh through `inim pipe`; none of INIM's own (ADR-028) |
| Agents and services | Within bounds the owner sets once, without a person (ADR-015 §14) |
| Destination | Persistent; one lane per 78 contacts (ADR-023) |
| Authorization | Per-peer, client-generated keys; bootstrap creds short-lived and rotated |
| Group transport | MLS-carried `transport.offer`; policy `ask`/`auto`/`never` |
| Commit ordering | Engine convergence (ADR-004 maps and verifies) |
| Revocation vs group removal | Separate operations |
| Storage | SQLCipher ×2 (engine store of record + INIM transport/contacts), single owner daemon |
| Transit | User option (on/off, share %) |
| Agents | First-class; JSON-RPC + MCP; untrusted-content rule |
| Android | Embedded core and router; no open I2CP port |
| Clearnet | None at the messaging layer; reseed/link layer disclosed |
| Large groups | Tiers A mesh / B hub-hosted MLS / C community mode (ADR-016); no per-member MLS promise at 10⁴+ |
| Bridges to Nostr/WhiteNoise | None |
| Android distribution | GitHub Releases (signed, reproducible); F-Droid opportunistic; no Google dependency; no clearnet self-update |

---

## 19. Relay readiness (future I2P-hosted relays)

Not built in v0.5, but the design MUST NOT preclude it:

- The outbox targets a `DeliveryTarget` (`Peer` | `Relay`) abstraction; today only `Peer` exists.
- Reserve frame types `MAILBOX_PUT`, `MAILBOX_GET`, `MAILBOX_ACK`, and a `KP_PUBLISH/KP_LOOKUP` pair (the relay analogue of Marmot's KeyPackage publication).
- A relay is itself a Secret-LeaseSet service — an I2P service, never a Nostr relay. Depositors and fetchers are individually authorized clients; it stores only opaque frames (already MLS-encrypted); it never holds MLS secrets or file keys. Where group state names relays or hubs, it uses the I2P routing app component (§6.6), never a Nostr relay field.
- Open questions for ADR-012: authorization and abuse control, quotas and retention, deletion, who a relay learns about (depositor/fetcher Destinations), and incentives for volunteers.
- Member-as-relay (§6.8) is the interim mechanism and its frames are designed to be reused by relays.
- **Group hub role (Tier B/C, §6.6):** a hub is a relay bound to one or more groups. Reserve frame types `HUB_JOIN`, `HUB_EVENT`, `HUB_SYNC`. Members hold a client credential for the hub only. The hub fans out opaque frames, keeps the event log for catch-up, and may be run by the group creator on a headless node. Hubs can be replicated; ADR-016 decides how members choose among hubs and how a hub's disappearance is survived (members must be able to re-home to another hub using their own event log).
- **Volunteer hubs** are expected once hub code exists. A hub operator can observe member Destinations, timing and frame sizes, so the creator-run hub is the default and any other hub is chosen per group by its admins, shown to members, and replaceable (members re-home using their own event log). No hub is trusted with content, keys or membership decisions.
- **Personal hub** (first inside stage 12; it waits for neither group hubs nor E-11, E-12): a mailbox for its client, whose address a request can carry (ADR-024 keeps 168 bytes for it), so that two people need not be online together; and it can keep the client's requests in other people's boxes while the client is away: it gets slot seeds, sealed cells and a term, no secret. It can be the client's own INIM node that runs around the clock.
- Hub fan-out for very large groups needs a distribution structure (e.g., a tree of hubs); ADR-016 specifies it after E-12.

---

## Appendix A — i2pd fork requirements

| ID | Requirement | Why |
|---|---|---|
| F-1 | **Key ring (no legacy shared-key mode, eviction of cached LeaseSet and routing session on removal):** register client-auth private keys per remote Destination, keyed by the blinded-key identity (`SHA256(sigtype ‖ signing pubkey)`, as carried by b33), at runtime; when resolving that Destination's Encrypted LeaseSet the router derives the key from the request's blinded key (`requestedBlindedKey`), never from the rotating store hash; keys are zeroized on removal; lookups return a copy, not a raw pointer; each entry also carries the contact's ECIES static key set, and removal closes the sessions and tag sets keyed by that set (the routing-session eviction depends on it) | Stock `i2cp.leaseSetPrivKey` is a session-wide single key; per-contact credentials need N keys without N sessions |
| F-2 | Fork part (ADR-018): accept an unsolicited client-built LeaseSet as a republish (F-12) and emit the confirmation event `leaseset_verified` only when the floodfill's copy is byte-equal (F-5). The client list is built by the core | Revocation must be provable, not assumed |
| F-3 | Core requirement (ADR-018): pad the total T (client entries + leases) to buckets (§7.5); the fork accepts any count up to the format limit | Hide the real contact count |
| F-4 | Router-level allowlist keyed by remote ECIES static public key(s), checked in the New Session handler before payload delivery; zero-static-key sessions dropped; `close sessions/tagsets of key X` on revoke; with the allowlist on, no session opened to or used with a key that is not on it and a New Session Reply from one dropped (patch 0021, E-5) | Instant refusal; stale cached LeaseSets; the owner's own send cannot re-open a revoked contact's session |
| F-5 | Events over the control channel (CBOR, F-8): readiness, `leaseset_published` (sent, not a proof), `leaseset_verified` / `leaseset_verify_failed` (floodfill copy byte-equal or not), session up/down, drop counters | Visible status, no polling the web console |
| F-6 | Runtime transit policy (enable, share %, max tunnels) | §7.7 |
| F-7 | Strip everything not needed: proxies, SAM/BOB, address-book subscriptions, web console beyond a local diagnostic socket, tunnels.conf defaults | Only INIM traffic |
| F-8 | I2CP and the control channel over Unix socket / in-process pipe; no TCP listener by default | Other apps must not reach I2CP (it has no authentication) |
| F-9 | Datagram2 (protocol 19) and Datagram3 (20) over I2CP [M: present]; router-side sender check `inim.requireDatagramSender`; I2CP payload limit | ADR-002 |
| F-11 | I2CP lookup of blinded (b33) destinations using the session's own F-1 key ring (no fallback to the shared local destination), returning the resolved Destination to the session so `SendMsgTo` works; the core re-issues it after expiry and rotation | Stock I2CP cannot resolve Secret Destinations |
| F-10 | Reproducible builds, Android native library target (router as a library with a C API called by the core over FFI; no JNI bindings, ADR-008), pinned upstream base, patch series kept rebased [M: patch `0019`, `libinim_i2pd.so` reproducible]. The stop goes to its end also when clients leave at that moment (patch `0041`) | Maintenance |
| F-12 | I2CP ingestion of a client-built Encrypted LS2 with per-client DH auth: signature, blinded key of the day, expiry within that day, inner layer read with the self entry, store hash of that day; anything else refused; `inim.requireClientAuthLeaseSet` (ADR-018) | The core builds the LeaseSet (§7.1) |
| F-13 | Control-channel operations on the network database for the request box (ADR-024, ADR-025 A8, A9): `netdb.put` (a type-5 LeaseSet the core built, to the n nearest floodfills of a kind for the day of its `published`) and `netdb.get` (every different copy the n nearest hold for a key and a day, without stopping at the first, and how many hold none); the kind (i2pd or Java) from the RouterInfo; exploratory tunnels, a pair of its own per operation; nothing in the router's cache [M: patch `0029`] | Stock lookups give one copy and only today's place; the core must merge and check what floodfills hold |
| F-14 | A phone's router tells the network database nothing about itself (`trust.hidden`, patch `0031`): its RouterInfo goes to no floodfill and has no address; it connects only to routers that publish an address and are no floodfills; the last router of its inbound tunnels is one it is connected to; new identity at every start, kept in memory; no transit. No caps flag `H`: i2pd never sets it, so it would name INIM's phones ([design](../plans/f14-hidden-router.md)). In another network (`network.changed`, or when its own address is another one; patch `0035`) a new identity without a restart, Destinations stay; its Destinations come back one after another, so that nobody sees that they belong together; it connects to six routers only, in the same network the same six ([design](../plans/network-changed.md)) | The RouterInfo tells every floodfill when the router was switched on: the strongest trace of a phone |
| F-15 | ECIES sessions agreed on both sides [M: patches `0023`, `0024`]: a New Session taken once and only if recent; a New Session Reply answered and an unanswered session kept long enough; a revocation reaches every session of the contact. Since 2026-12-28 (patches `0038`–`0040`, [design](../plans/ratchet-replies.md)): every New Session Reply has an ephemeral key of its own; the key of a tagset's first message is kept; a session is received over for as long as the peer uses it | Messages after a pause were lost for up to two minutes; one of two sessions opened at once survived a revocation. Upstream repeats the keystream of all replies after the first |

---

## Appendix B — Secret LeaseSet ↔ I2CP option map (to be completed in Phase 1)

| Option | Side | Seen in i2pd source 2.58 | Direction / lifecycle to verify |
|---|---|---|---|
| `i2cp.leaseSetType` (5 = encrypted) | Owner session | [V] | Mandatory; reject sessions without it |
| `i2cp.leaseSetEncType` | Both | [V] | ECIES-X25519 (4) default |
| `i2cp.leaseSetAuthType` (1 = DH) | Owner session | [V] | Mandatory 1 |
| `i2cp.leaseSetClient.dh.nnn` | Owner session | [V] | Not used over I2CP: the core builds the client list (ADR-018) |
| `i2cp.leaseSetClient.psk.nnn` | Owner session | [V] | Not used |
| `i2cp.leaseSetPrivKey` | Client side | [V] | One key per session; replaced by F-1; **rejected** by the INIM fork |
| `i2cp.leaseSetSecret` | Both | absent in 2.61.0 and 3.0.0.1 | Blinding secret; out of scope unless the fork adds it |
| `inim.requireClientAuthLeaseSet` | Owner session (fork) | [M: F-12] | Refuses every LeaseSet that is not a client-built Encrypted LS2 with DH auth |
| `inim.allowlist`, `inim.allowlist.key.nnn` | Owner session (fork) | [M: F-4, also for I2CP sessions] | Inbound allowlist by ECIES static key; changed at run time over the control channel (F-8) |
| `inim.requireDatagramSender` | Session (fork) | [M: F-9] | Datagram2/3 only with a router-proven sender |
| `crypto.ratchet.inboundTags` | Lane session (v0.13) | present [V] | 1 024 on lanes (§7.11); effect on memory with 78 contacts to be measured in E-13 |

Each row requires: observed behavior on the pinned fork, a two-router test, and log evidence that does not expose secrets.

Verified on the pinned fork (patches 0001–0020): every row on two routers in stand mode `apb`, CI run 49414963486 [M]. B-01 and B-03 are enforced by patch 0020: an I2CP session that can publish its LeaseSet must set `inim.requireClientAuthLeaseSet=true` and may not ask for another type or auth type, and a PSK-authorized LeaseSet is refused.

---

## Appendix C — Phase 1 experiments

| ID | Question | Pass criterion |
|---|---|---|
| E-0 (Phase 0) | MDK engine over an INIM transport stand-in, no Nostr transport crate: 1:1 and group, concurrent commits, crash safety, no relay list, Welcome sizes | Engine pin decided (ADR-001); criteria in `e0-test-matrix.md`; local results 2026-12-14 all rows pass (`e0-results.md`), CI run of record [49204527254](https://github.com/kidulinim/inim/actions/runs/49204527254) done |
| E-1 | Secret LeaseSet with DH auth between two independent routers works end-to-end; cases: right key, wrong key, no key, key removed with a cached LeaseSet (cache evicted), key removed after an **established two-way session** (session closed), LeaseSet expired (core re-resolves), LeaseSet without client auth (core rejects); key ring filled by a test-only preload file | Authorized connects; unauthorized fails; after key removal no further delivery, also over an established session; no secrets in logs |
| E-2 | Key ring (F-1) with ≥ 20 remote Destinations on one session | Correct key per peer |
| E-3 | Datagram2/3 vs streaming: latency (cold/warm), delivery rate, throughput, MTU | [M] A: datagram-first (ADR-002); frame-layer requirements in §7.4 |
| E-4 | Can a server reply to a client whose LeaseSet it cannot decrypt? | [M] Yes, by identity, until the client's bundled LeaseSet expires (§6.5 step 3) |
| E-5 | Runtime revoke: time to effect, cached LeaseSet, active sessions | [M] Claims hold with fork patch 0021 (F-4 both ways); §7.9 B corrected: steps 3 and 4 before step 2 (`e5-results.md`, CI run 49534927143) |
| E-6 | Maximum client entries per Encrypted LeaseSet; padding behavior | [M] T ≤ 82; padding of the total in buckets (§7.5) |
| E-7 | Router/core restart persistence of Destination and authorization | [M] No key regeneration: the router keeps no key or authorization of a Destination; after a core restart, a router stop (SIGTERM, SIGKILL) and a router data reset the core's keys, session options and key ring restore it, a revoked contact stays refused (`e7-results.md`, CI run 49882418809) |
| E-8 | Android resource use: tunnel quantities, transit on/off, battery | Defaults chosen |
| E-9 | Traffic audit | [M] The router originates only router links and reseed; INIM's Encrypted LS2 and tunnels work through stock i2pd 2.61.0 and 3.0.0.1 floodfills; `inimd` joins the audit in Phase 4 (`e9-results.md`, CI run 49882418809) |
| E-10 | Does a Datagram path accept ≥ 8 KB reliably; fragmentation thresholds | MTU fixed |
| E-11 | OpenMLS/MDK cost at 100 / 1 000 / 5 000 / 10 000 members on a mid-range phone and a desktop: tree memory, Welcome size, commit creation/processing time, batched-commit behavior | Tier B cap and commit-window defaults chosen |
| E-12 | Hub fan-out over I2P: throughput and latency for one hub serving N connected members, and for a tree of hubs; behavior when a hub disappears | Tier B/C distribution design chosen |
| E-13 (v0.13; [plan and first results](../plans/e13-plan.md)) | Stream plane on the CI stand, then between two machines on the real I2P network: integrity, wrong key, loss, messages beside a download, restarts, lost tags, silence, five contacts, two lanes, 45 minutes, revocation, another network, a hidden router; NTCP2 and SSU2; `aws-lc-rs` on Android and Windows | Rows S1–S18 of [e13-test-matrix.md](../plans/e13-test-matrix.md); real-network speed and round trip recorded; ADR-026 accepted or changed |
| E-14 (v0.13) | Online schedule: what an outsider sees of a lane and its router in normal mode, in hidden mode (`trust.hidden`) and with random publishing intervals; tunnel build success and speed in hidden mode on the real network | Numbers for the owner's decision (App. E); §14.2 updated |

---

## Appendix D — ADR index

001 Upstream pinning (MDK tag, Marmot spec commit) · 018 Encrypted LeaseSet construction in the core (I2CP) — accepted, Option A · 019 Key-ring fallback policy — accepted · 020 Relay list in Marmot objects (none; I2P routing component for hubs) · 021 INIM I2P transport binding for Marmot · 002 Data plane (datagram vs streaming) · 003 Serialization (deterministic CBOR, accepted) and INIM application kind registry · 004 Commit ordering: mapping to the engine's convergence and its verification · 005 Card/Invitation/Enrollment/profile formats, state machine, enrollment and link Destinations, public contact link, migration — decisions accepted 2026-12-17, wire formats frozen 2026-12-18 · 006 Group mesh and gossip bounds · 007 Storage: engine store of record + INIM database, key management · 008 Router embedding, I2CP access control, Android service type · 009 Transit policy · 010 File transfer (Marmot's encryption, a random key per file in the offer, an INIM locator, no Blossom) — accepted 2026-12-28, wire formats with the patch · 011 Calls · 012 I2P relays · 013 Public group discovery · 014 Multi-device · 015 Agent API, approvals, MCP · 016 Large groups (upstream-first; Tier B hubs, Tier C community mode, Light MLS vs epoch-keyed channels as fallback) · 017 Optional wake-up service hosted inside I2P · 023 Lanes: further Destinations of a profile when one LeaseSet is full — accepted 2026-12-17 · 024 Discovery by npub: the request box — accepted 2026-12-22 (second edition) · 025 Core ↔ transport interface (sans-IO actions and events; replaces the §7.10 trait as the boundary) — accepted 2026-12-18 · 026 Stream plane (QUIC over Datagram3 on the lanes) — accepted 2026-12-28, its numbers after E-13 · 027 Contact services, gateway and browser wall — accepted 2026-12-28 · 028 A terminal of INIM's own — not built; ssh through `inim pipe`.

---

## Appendix E — Open questions for the project owner

**Decided by the owner (v0.6):** desktop/headless transit on at 50 %, Android off by default; no bridges to Nostr/WhiteNoise; Android distribution via GitHub Releases, F-Droid if it works out, no Google Play; group size must not be architecturally capped (tiers in §6.6).

**Open:**

**Also decided (v0.7):** very large communities follow whatever Marmot/WhiteNoise specify (ADR-016 upstream-first); volunteer hubs are welcome, creator-run is the default; push only through a wake-up service hosted inside I2P (ADR-017), enabled by default and switchable by the user, never FCM or clearnet; release keys live on the owner's computer with an encrypted backup on the owner's server.

**Open:**

1. Whether and when to move the release keys to a hardware token (§10.1 sets the rules; the owner holds the keys on their own computer for now).
2. If Marmot/WhiteNoise still have no large-group design when Phase 12 starts: choose between Light MLS and epoch-keyed channels (ADR-016), including which guarantees are acceptable for communities of 10⁴+ members.

**Also decided (2026-12-14):** E-10 belongs to the Phase 1 exit gate.

**Also decided (2026-12-17):** enrollment under the F-4 allowlist through a separate enrollment Destination (§6.5, ADR-005); a public contact link, multi-use and revocable, off by default, with a request queue and a blocklist by npub (§6.5, ADR-005); lanes when one LeaseSet is full (§7.2, ADR-023); Phase 4 starts before the Phase 1 gate; LeaseSet padding: one bucket, T = 82 (§7.5), and a cap of 8 lanes (L2's recommendations, confirmed by the owner; the real-network numbers of Phase 4 can reopen the padding); discovery by npub, asked at first start with "yes" preselected, off by default for agents and headless profiles (§6.5, ADR-024; since 2026-12-22 a request box, without the record about oneself and the helpers decided first); a router in Rust is evaluated after the app works end to end (Phase 13+ "pure-Rust router" unchanged).

**Also decided (2026-12-18):** a contact request carries an optional unverified name (≤ 64 characters) and note (≤ 256) under one text rule for names and notes (ADR-005); WP4's register rows close as in p4-plan D10 — formats on their vectors, the state machine's rows (D01, D02, AC-T-02, AC-T-03) on the simulated network, AC-T-04 after one stand scenario, the rows that depend on real authorization and revocation only on the stand.

**Also decided (2026-12-28, v0.13):** files, contact services and ssh are part of the plan, with independent agents as full users of them (owner). With it, on L1's recommendation:

1. Phase 9 and the first part of 9b follow Phase 6 and do not wait for Android; E-13 starts now.
2. Own devices are separate npubs (§6.13), not one npub on several devices.
3. Web services do not open on a system without a proven wall, Android included, instead of opening with a warning.
4. No terminal and no screen sharing of INIM's own; ssh through the pipe (ADR-028).

**Open (v0.13):** after E-14: hidden mode or random publishing intervals for computers, and for whom. Hidden mode means no transit, against the desktop default of 50 % (§7.7).

---

## Appendix F — Sources used for [V] statements (checked 2026-11-13)

- Marmot "Build with Marmot": https://whitenoise-web.vercel.app/build (event kinds, ciphersuite, identity model, MIP status, Welcome size note)
- MDK constants (closed `mdk-core` line, superseded in v0.12): https://docs.rs/crate/mdk-core/latest/source/src/constant.rs
- MDK repository: https://github.com/marmot-protocol/mdk (OpenMLS-based, SQLCipher-backed storage, agent-control crate)
- Marmot credentials: https://marmot-protocol.github.io/marmot-ts/core/credentials.html (BasicCredential, 32-byte npub)
- i2pd option constants: https://sources.debian.org/src/i2pd/2.58.0-1/libi2pd/Destination.h
- I2CP documentation: https://geti2p.net/en/docs/protocol/i2cp (client must implement streaming; leaseSet options)
- Datagram types: https://geti2p.net/spec/datagrams and Proposal 163 (Datagram2/3, 0.9.66; implementation support listed as TBD)
- Vector group chats (MLS/Marmot, up to 100 members): https://vector-privacy.gitbook.io/vector-privacy/vector-messenger/features/group-chats
- Vector Communities (Concord, non-MLS): https://github.com/vectorprivacy/vector
- MLS RFC 9420 (scale "two to thousands"): https://www.rfc-editor.org/rfc/rfc9420
- Light MLS drafts: https://www.ietf.org/archive/id/draft-kiefer-mls-light-00.html

Added in v0.12 (checked 2026-12-13):

- MDK repository and tags (engine `cgka-engine`, `storage-sqlite`, upgrade guides `docs/integration/`): https://github.com/marmot-protocol/mdk (tag `v0.23.0`, commit `64d29df9`; `mdk-core` crates removed in `9db9dbc0`, 2026-07-02)
- Marmot specification v2 (identity, transports checklist, app component registry): https://github.com/marmot-protocol/marmot (MIP files removed in `c47436a6`, 2026-07-02)
- OpenMLS security advisories: https://github.com/openmls/openmls/security/advisories
- Phase 1 reports in this repository: E-1, E-2, E-4, E-6, F-4…F-9, ADR-018 (`docs/plans/`)

Added in v0.13 (checked 2026-12-22):

- quinn-proto advisories: https://rustsec.org/advisories/RUSTSEC-2026-0340.html, https://github.com/quinn-rs/quinn/security/advisories/GHSA-465w-v9q3-7j98, https://nvd.nist.gov/vuln/detail/CVE-2026-142232 (checked 2026-12-28)
- Marmot encrypted media v2 and its group component: https://github.com/marmot-protocol/marmot (`features/encrypted-media.md`, `app-components/group-encrypted-media-v2.md` at `2f213a4`); MDK `v0.23.0`, `cgka-engine/src/app_payload.rs`
- ECIES-X25519-AEAD-Ratchet (New Session Reply, replay protection, confirmation): https://geti2p.net/spec/ecies; i2pd master `fbae70e`
- QUIC RFC 9000, 9002; raw public keys RFC 7250; `.localhost` RFC 6761
- Locating I2P services by their online schedule, NDSS 2026: https://www.ndss-symposium.org/wp-content/uploads/2026-f114-paper.pdf
- Herrmann, Grothoff, "Privacy-Implications of Performance-Based Peer Selection by Onion-Routers", PETS 2011: https://www.net.in.tum.de/fileadmin/bibtex/publications/papers/herrmann2011pet.pdf
- rustls and its providers: https://github.com/rustls/rustls; quinn: https://github.com/quinn-rs/quinn

---

**Single source of truth for the coding agent.** Implement phase by phase. Use the pinned MDK engine for Marmot/MLS and do not modify it. Keep MLS membership and I2P authorization separate. Never put a long-lived private authorization key on the wire. Do not bypass Secret LeaseSets. Do not put protocol logic in frontends. Treat message content as untrusted data. Verify every [TV] item against the pinned fork and real two-router tests before claiming it works.

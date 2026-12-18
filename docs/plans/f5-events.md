# F-5 — events over the control channel

**Status:** implemented (fork patch `0009`). Criteria:
[`f5-test-matrix.md`](f5-test-matrix.md). Results: [`f5-results.md`](f5-results.md).

**Sources:**
- spec v0.11 App. A F-5: "Events over the control channel (CBOR, F-8): tunnel
  readiness, LeaseSet published, peer connect/drop, auth failure counters";
- ADR-018: two LeaseSet events (`leaseset_published`, `leaseset_verified`), fact 6
  (upstream's type-5 publish verification compares the router's own buffer), C-6
  (`router_confirmed` only on `leaseset_verified`);
- F-2, fork part: the confirmation event (here `leaseset_verified`).

The channel, framing, CBOR profile and request rules are those of F-8
([`f8-control-channel.md`](f8-control-channel.md)); protocol version stays 1.
F-5 adds two operations and the `ev` message.

## 1. Subscription

| `op` | Arguments | Result |
|---|---|---|
| `subscribe` | `dest`, optional `events` [text…] (1…8 distinct names since patch `0022`, 1…7 before; all if absent) | `ready`, `inbound`, `outbound`, and if the destination has a LeaseSet: `leaseset` {`store_hash`, `published`, `verified`} |
| `unsubscribe` | `dest` | — |

- A subscription belongs to one connection and one destination **object**. If
  an I2CP session is ended and created again, the new session is a new object:
  subscribe again.
- A second `subscribe` for the same destination replaces the event filter.
- An unknown or repeated event name, or an empty list → `bad_args`; an unknown
  destination → `unknown_dest`.
- The response is sent before any event of that subscription. The snapshot in
  it is taken in the destination's thread; events after the snapshot follow the
  response.
- `hello` now lists eight operations: the six of F-8, `subscribe`,
  `unsubscribe`.

## 2. Event messages

```text
{ t: "ev", ev: <name>, dest: bstr32, seq: <uint>, ...fields }
```

`seq` counts the events of one connection from 1, without gaps.

| `ev` | Fields | When |
|---|---|---|
| `ready` | `ready` (bool), `inbound`, `outbound` (tunnel counts) | `IsReady ()` changes: own LeaseSet present and not expired, and an outbound tunnel. Checked when a LeaseSet is installed, when the tunnel pool gains or loses a tunnel, and on the cleanup timer |
| `leaseset_published` | `store_hash`, `published` | A floodfill acknowledged the store (DeliveryStatus). **Not a proof**: the floodfill sends it before it validates the store (ADR-018 fact 6) |
| `leaseset_verified` | `store_hash`, `published` | The verification lookup returned a copy byte-equal to the version published. This is the confirmation of ADR-018 C-6 and F-2 |
| `leaseset_verify_failed` | `store_hash`, `published`, `reason` (`not_found` \| `different`), `found_published` (the copy's `published`, 0 if none) | The verification lookup found nothing or a different version; the router publishes again |
| `session_up` | `static` (the peer's ECIES-X25519 public key), `dir` (`in` \| `out`) | An ECIES session entered the session map: inbound on its New Session, outbound on the New Session Reply |
| `session_down` | `static`, `reason` (`expired` \| `terminated` \| `revoked` \| `replaced`) | It left the map: expired, ended by the peer or a send error, revoked (F-1 key removal or F-4 allowlist removal), replaced by a restarted session |
| `drops` | `not_allowlisted`, `anonymous`, `elgamal`, `auth_failed` (totals) | F-4 drop totals, at the same cadence as the F-4 log line: at once for the first drop after a quiet minute, then at most once per 60 s. `status` always gives the current totals |
| `outbound_refused` | `remote` (the remote Destination's identity hash), `static` (the ECIES-X25519 key of its LeaseSet that was refused; all zero if it has none), `reason` (`allowlist` \| `pinned`) | Patch `0022`: `GetRoutingSession` gave no session to a Destination — F-4's outbound refusal (`allowlist`, patch `0021`), or, with `inim.pinRemoteKeys=true`, a key the key ring does not pin for that remote (`pinned`). One event per refusal: over I2CP one per refused send (its `MessageStatus` is 5). ADR-025 amendment item 2 |

`published` is the LeaseSet's `published` field in seconds; for type 5 the
outer layer's. `store_hash` is the 32-byte NetDb key (for type 5 the daily
blinded store hash). Static keys and store hashes are public values; no event
carries private key material.

"Auth failure counters" of App. A F-5 are the F-4 counters: `auth_failed`
counts New Sessions whose payload AEAD failed after the allowlist matched;
the other three count refusals. A failed b33 lookup (no key-ring entry, wrong
key) already reaches the I2CP client as a HostReply error; F-5 does not
duplicate it.

## 3. The verification fix (ADR-018 fact 6)

Upstream verifies a published LeaseSet by looking it up 5–8 s after the
DeliveryStatus and comparing. For type 5 the comparison object was built from
the router's **own** buffer, so any answer counted as verified, even an older
version.

Patch `0009` changes this:

- The copy is built from the bytes the floodfill sent.
- The copy is accepted only for the store hash being verified, and only if its
  outer signature holds.
- `HandlePublishVerificationResult` compares it byte for byte with the version
  that was published:
  - equal → `leaseset_verified`, next check in 100 s (upstream interval);
  - different or missing → `leaseset_verify_failed` and a new publish
    (upstream behaviour), and the destination no longer counts as verified.

Unchanged upstream log lines (`Published LeaseSet verified for …`, used by
the E-1 stand) stay. New Info lines carry the store hash and `published`:

- `Destination: F-5: LeaseSet store acknowledged, …`;
- `Destination: F-5: published LeaseSet verified, …`;
- `Destination: F-5: floodfill copy differs, …`.

## 4. Threading

- `DestinationEventListener` (`libi2pd/Garlic.h`) is set, read and called only
  in the destination's thread. `subscribe` sets it there.
- The tunnel pool calls `OnTunnelPoolChanged ()` from the tunnel thread; the
  destination posts the readiness check into its own thread.
- The control channel's listener builds the event map in the destination's
  thread and posts it to the control thread. There it goes to every connection
  with a matching subscription.
- After the control server stops, posts are dropped (the F-8 poster).

## 5. Limits

- At most 4 096 frames wait for one connection. A connection that does not
  read is closed; others are not affected. The core reconnects and
  subscribes again, and the snapshot gives it the current state.
- No event is logged per occurrence; `subscribe` and `unsubscribe` are logged
  like other operations, without key material.

## 6. Not covered by the stand

- `session_down` with `expired`, `terminated` and `replaced`, and `ready`
  going false. Each needs minutes of real time or a peer-side termination; the
  code paths are one line each next to the covered ones.
- `leaseset_verify_failed` on a live network. It needs a floodfill that keeps
  an older copy. Unit test E3 covers the comparison and both failure reasons
  with real Encrypted LeaseSets, and mutation M1 shows that a copy built from
  the router's own buffer is caught.

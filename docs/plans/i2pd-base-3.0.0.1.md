# The fork's base: from i2pd 2.61.0 to i2pd-hardened 3.0.0.1-hardened2

Owner decision of 2026-12-24, proposed by the first expert, agreed by the
second. One dedicated change by the rule of
[UPSTREAM.md](../../i2pd-fork/UPSTREAM.md#rules-f-10): new pin, regenerated
patches, every compatibility test of the fork, and this note. No new function
of the fork comes with it: F-13 and F-14 follow on top.

## Why

- 2.61.0 is of 2026-07-20. 3.0.0.1 (2026-10-22) has 848 commits more, among
  them dozens of length checks on what comes from the network and corrections
  of memory errors. The second expert checked six by the code that our tree
  with `0001` … `0025` lacked:

  | Upstream commit | Where | Missing on 2.61.0 |
  |---|---|---|
  | `bf594a74` | `NTCP2.cpp` | an I2NP block is at least 9 bytes |
  | `bf594a74` | `NetDb.cpp` | the length of a DatabaseLookup and of its reply key |
  | `bf594a74` | `Datagram.cpp` | room for a Datagram2's signature after its options |
  | `a5d4896a` | `LeaseSet.cpp` | the length of an Encrypted LeaseSet2's outer layer |
  | `82047ccb` | `Destination.cpp` | the length of DeliveryStatus and TunnelTest |
  | `cc77898b` | `ECIESX25519AEADRatchetSession.cpp` | the whole block header |

- F-13 works in the network database code, which changed much in 3.0.
- Upstream's development branch corrects on after the release. The project's
  own public build [i2pd-hardened](https://github.com/kidulinim/i2pd-hardened)
  takes those corrections one by one onto the release and carries ours. With
  it as the base a correction is made once, for the public builds and for
  INIM.

## The base

`github.com/kidulinim/i2pd-hardened`, tag `3.0.0.1-hardened2`, commit
`a9e389b932193a6b1a562110e3a554b29f0c2719`: upstream's release 3.0.0.1
(`56958857`) and 67 commits, 51 of upstream's branch `openssl` picked with
their authors (up to `164471a6`, 2026-12-23) and 16 of the project. A fixed
commit, not a branch: `openssl` itself changes every day in ECIES and SSU2.
Its CI: runs 51402545520, 51404323749 and 51404332731, Debian 13, amd64 and
arm64.

## What becomes of the series

25 patches become 20. **The numbers stay**, so what refers to a patch by its
number stays right; the missing numbers are in the base.

| Patch | Now |
|---|---|
| `0001` … `0010`, `0015`, `0016`, `0019` … `0022` | the same, carried over |
| `0011` (E-6) | what is INIM's: F-12 refuses an Encrypted LeaseSet2 over 4 040 bytes. The two corrections (DatabaseStore sized to the LeaseSet, `VerifySignature`) are in the base |
| `0012` (F-9) | the sender check. The payload limit of `SendMessage` is in the base |
| `0014` (F-7) | also the torrents client, new in 3.0 and built by default there: a tracker, DHT and an RPC server over TCP. The logger's drain is in the base |
| `0013`, `0017`, `0018`, `0023` | in the base |
| `0024`, `0025` | in the base but for INIM's policy, which is the new `0024`: a revocation reaches every session, the allowlist is checked on every message and before a session is put back into use, a reset detaches |

Their unit tests stay, whichever side the code is on now; INIM's versions of
`test-ratchet-sync` and `test-new-session-replay` replace the base's.

## What changed upstream in the code the patches touch

Read in full: the difference `635b013a` … `a9e389b9` of `Destination`,
`Garlic`, `ECIESX25519AEADRatchetSession`, `LeaseSet`, `I2CP`, `NetDb`,
`RouterContext`, `Transports`, `Tunnel`, `TunnelPool`, `TransitTunnel`,
`Reseed`, `Config`, and the daemon. **No new way around a rule of the fork**:
sessions still come only from `GetRoutingSession` (F-4, pinned keys) and
`HandleNewIncomingSession` (F-4), remote Encrypted LeaseSets only from
`HandleDatabaseStoreMessage` (F-1), a client's LeaseSet only through
`LeaseSet2Created` (F-12). What behaves differently:

1. **Publishing.** With no floodfill left to try the router clears the list of
   those excluded and tries again after 11.2 s; 2.61.0 cleared the list and
   waited for the next event (the stand's stop at TS1 of 2026-12-22). The
   timeouts are 1.4 s (publish) and 1.2 s (lookup) plus the latency of the
   tunnels used, before 1.8 s and 1.6 s flat.
2. **A remote LeaseSet replaces the one in use only after its signature was
   verified** in an object of its own; one of the old type is not taken from a
   ratchet session; a floodfill checks that a LeaseSet's key matches it.
3. **A garlic clove for a tunnel** carries only a delivery confirmation; a
   garlic message in a garlic message to the router is refused.
4. **I2CP**: every message is checked for its length first; a `HostReply`
   carries the session id of the lookup.
5. **The daemon** handles signals in its loop, not in the handler; key files
   are created readable by the owner only.
6. **Stopping** a destination runs in its own thread, at most 10 s.
7. **Configuration**: nothing new but reseed servers. No surface but the
   torrents client was added.
8. **The build** needs C++20 or later. `NEEDED_CXXFLAGS` on the command line,
   the way of the test-hook builds, replaced the standard the makefile sets;
   `0003` corrects that.

Open on 2.61.0 and here, and next: a LeaseSet in its last 5 s is refreshed by
the plain identity hash ([e7-results.md](e7-results.md), finding 6).

I2CP options and Datagram2/3 in the sources of the new base:
[i2pd-3.0.0.1-base.md](../verification/i2pd-3.0.0.1-base.md).

## Criteria (fixed on 2026-12-24, before the first CI run)

| # | Criterion |
|---|---|
| BU1 | `build-i2pd-fork`, job `build`: the series of 20 applies with `git am` on the pinned commit (V1, V4), both images build, `i2pd version 3.0.0`; every unit test of the fork passes in both images, `test-leaseset-verify` of the base added (V2, V5, V6) |
| BU2 | the F-7 checks in both images, now with the torrents client: no `Torrents*.o` in the library, no symbol `i2p::torrents::`, `make TORRENTS=yes` refused (N1, N3, N4); in the test-hook image a `torrents` section of `tunnels.conf` creates nothing and opens no RPC port (C4) |
| BU3 | job `e1`: the 33 modes PASS with their criteria unchanged; in `e9` the floodfills are stock 2.61.0 and 3.0.0.1 as before, so the new base talks to both (`e7`'s probe asks for the address before every datagram since the commit before this one: [e7-results.md](e7-results.md), finding 6) |
| BU4 | job `f10`: V9, V10 (the Android library, reproducible builds) |
| BU5 | `build-core`: `msrv`; `core` C1–C9; `p4-stand` P1–P13 with every row of WP3, WP4 and WP5 unchanged |

Changed with the base, nothing else: the version string (E0 of
[f10-test-matrix.md](f10-test-matrix.md): `"3.0.0"`), and the rows named in
BU2 of [f7-test-matrix.md](f7-test-matrix.md).

## Results

**Status: BU1 … BU5 met.** Implemented 2026-12-24 (L1, first expert); CI runs
of record [51476346084](https://github.com/kidulinim/inim/actions/runs/51476346084)
(`build-i2pd-fork`) and
[51476331883](https://github.com/kidulinim/inim/actions/runs/51476331883)
(`build-core`), both on `d9a89d4`, read by L1 in `ci-evidence`: every job
success at the first attempt; `build` V1 … V6 ok; `e1` in five parts, 33 modes
PASS, none on a retry (`e7` at its first attempt, delivery again after 26 …
63 s); `f10` V9, V10 ok; `core` C1–C9 ok; `p4-stand` P1–P13 ok, every stand
started at its first attempt. No criterion changed.

Local, Ubuntu 24.04, gcc 13.3, the pinned commit cloned from GitHub and the
20 patches applied by `apply-patches.sh` (tree `a0ad9ca7`):

- **Each patch alone:** the 20 trees of the series each build.
- **Job `build`**, its steps run as they stand in the workflow: both images
  build; 20 unit tests of the fork and `test-leaseset-verify` pass in both; the F-7
  build and surface checks pass in both (99 and 97 checks), `e9-coldstart` in
  the regular one; `ci-evidence.sh` on that log: V1 … V6 ok.
- **Job `f10`**, the same way: `libinim_i2pd.so` for arm64-v8a built, its
  checks pass; the Linux router and the Android library each built twice and
  identical (V9, V10).
- **`e1`:** the 33 modes PASS, none on a retry; `e1-selftest.sh` passes. `e7`
  with the new probe: PASS in both of two more runs,
  delivery again after 21 … 62 s, no lookup by a plain identity hash.
- **`p4-stand.sh`** in full, with the node of WP4 patch D10.1: every stand
  started at its first attempt; WP1's rows, the four modes `els1` …
  `elsrevoke`, TS1 … TS23, RD1 … RD9 and NE1 … NE7 PASS. WP4's part ran over
  UTC midnight: SD4 and SD8 FAIL, neither for the router
  ([p4-test-matrix.md](p4-test-matrix.md), "The stand and UTC midnight";
  `p4-stand.sh` has a guard now). The part again, away from midnight: SD1 …
  SD11 PASS, as in the run before with the same code.
- The former series and the new one compared hunk by hunk (`git range-diff`):
  every hunk that is gone is in the base.

## 2026-12-29: hardened3

One dedicated change again, by the same rules. The fork now stands on
`3.0.0.1-hardened3`, commit `1c416e1e5cb857eedc9f899d42deb95b06148fe9`, the release of
the project's public build of the same day.

**Why.** Thirteen corrections the fork had made since the last move were in the fork alone:
every i2pd user needs them, and one of them is a security fault (`0038`). They were released
in hardened3, each with a test that fails on the code of before; a copy of them here would
have to be kept equal by hand. And six corrections of upstream's branch `openssl` come along.

**The series: 38 patches become 27.** The numbers stay.

| Patch | Now |
|---|---|
| `0027`, `0028`, `0030`, `0032`, `0033`, `0034`, `0036`, `0038`, `0039`, `0040`, `0041` | in the base |
| `0026` | what is INIM's: a session of the core asks by no identity hash, and a contact's blinded key goes with its entry in the key ring. The map of these keys is the base's now, with a mutex of its own |
| `0035` | without the order in which `NTCP2Server::Stop` ends things |
| `0001`, `0014`, `0020`, `0024`, `0029` | the same; each also fits a test of the base to INIM's rules (UPSTREAM, "In the base") |
| the others | the same, carried over |

**What came from upstream**, and what it means here:

| Commit | What | Here |
|---|---|---|
| `640f92a7`, `7ef6f67f` | a peer's next key is taken only when the present tagset has been used far enough, and one new tagset waits at a time; the old one ends when the first message comes over the new | the only change in the ratchet code. A contact's session comes to it after thousands of messages one way |
| `8c84fee3` | the end of a session whose client makes no LeaseSet in time runs in the I2CP server's thread | the same thread that ends the others (`0041`'s reason) |
| `a45a0000` | a router that is no floodfill answers a lookup of a RouterInfo with its own or a floodfill's only | `netdb.get` and a hidden router ask floodfills only |
| `740c15b6`, `a8f38618` | the end of proxies on a reload; a stream that is deleted while it handles a packet | neither is in INIM's router: no proxies are built, and its streams run over datagrams |

**The new tree against the one of before**, without comments: the lines of these six
commits, the mutex of the blinded keys, and nothing else.

**Tests of the client library** link it with all it refers to, as in the base. Without
`libi2pdlang.a` the linker of Debian 13 made programs that did not start; Ubuntu's, on which
CI runs, did not mind.

### Criteria (fixed before the first CI run)

| # | Criterion |
|---|---|
| BU6 | `build-i2pd-fork`, job `build`: the 27 patches apply with `git am` on the pinned commit, both images build, every unit test passes in both, with the base's `test-leaseset-request` and `test-router-info-age` added (V1 … V6) |
| BU7 | jobs `e1` (36 modes, criteria unchanged) and `f10` (V9, V10) |
| BU8 | `build-core`: every row of `p4-stand` with its criterion unchanged |

### Results

CI runs of record on `e1e9c32`, 2026-12-29:

| # | Result |
|---|---|
| BU6 | **OK** — [52582744354](https://github.com/kidulinim/inim/actions/runs/52582744354), job `build`: V1 … V6 ok, every unit test in both images |
| BU7 | **OK** — the same run: `e1`, 36 modes of 36, and `f10`, V9 and V10 ok |
| BU8 | **OK** — [52582744403](https://github.com/kidulinim/inim/actions/runs/52582744403): `p4-stand`, 124 rows, none failed, P1 … P20 ok; `core`, 834 tests |

# E-13 — Stream plane: test matrix

With spec v0.13 (§7.11, App. C) and ADR-026; rows S1–S14 as in the draft of 2026-12-22,
S15–S18 added on 2026-12-28 and made more precise on that day and the next (S15, S16, S18). The criteria are fixed before the first run and do not change after it without
the owner's decision.

Stand: the four-router loopback stand (`e1-stand.sh`) with a lane's session
options (Encrypted LeaseSet, F-4, F-9, pinned keys, `inboundTags` 1024). Paths
are made by a test-only hook in the test-hook image: *fast* (no delay), *usual*
(1.5 s round trip, 0.5 % loss, 200 KB/s of tunnel messages), *bad* (3 s, 2 %,
60 KB/s).

| # | Row | Pass |
|---|---|---|
| S1 | Integrity | 16 MiB each way, both controllers, fast and usual path: SHA-256 equal |
| S2 | Identity | A connection with another key, an old key and no key: refused; the unit never reaches the QUIC layer when the contact has no key |
| S3 | Loss | Every tenth packet dropped: 2 MiB arrive intact |
| S4 | Messages beside a download | 90 % of the frames acknowledged within two round trips, usual and bad path |
| S5 | Node restart | Either node ends and starts during a transfer: it continues within 60 s |
| S6 | Router restart | One router stops and starts: the same connection continues |
| S7 | Tags | 450 units lost in a row: the path works at once |
| S8 | Silence | A connection without an open stream: no packet for 110 s; closed at 180 s without one |
| S9 | Five contacts | Five downloads at once, usual path: at most 2 % of the packets lost, frames as S4 but within four round trips |
| S10 | Two lanes | Downloads on two lanes at once: no NTCP2 session closed for its queue; the router-wide ceiling chosen from this row |
| S11 | Long transfer | 45 minutes: no pause over 30 s; no lookup of a plain identity hash at the floodfills (router logs, with a planted one as proof that the check sees it) |
| S12 | Revocation | Contact revoked during a download: no packet delivered after the router's answer. Revoked while a `CONNECTION_CLOSE` for it is kept: none is sent any more, also after `network.changed`; the same after another stream key and with the profile locked |
| S13 | Transports and platforms | S1, S4, S9 over SSU2 only; `inim-stream` builds and passes its unit tests for Android arm64 and Windows |
| S14 | Real network | Two machines, 24 hours: round trip, speed and loss recorded, S4 judged with the measured round trip |
| S15 | Another way (`0037`) | Usual and bad path, a download and then single requests with pauses of 5 s and 70 s: the router's changes of way are counted; the download is no slower than 90 % of the same with the rule off; 200 requests for each pause (for 70 s: ten contacts at once, 20 each), 90 % of them within 1.25 times the same with the rule off |
| S16 | Another network (`0035`) | One side calls `network.changed` during a download: the same connection goes on within 60 s, nothing is lost or doubled. The network is away for 90 s and for 150 s, usual path, once at the sender and once at the receiver, and `network.changed` follows: the same connection goes on within 15 s. For 240 s: the download goes on over a new connection within 90 s. The way between the routers is dead for 30, 90 and 150 s, usual path, and nobody calls `network.changed`: the same connection goes on within 30 s |
| S17 | Hidden router (F-14) | S1, S4, S9 with a hidden router at one end: no NTCP2 session to its neighbours closed for its queue, frames as in S4 and S9; the ceiling for a phone chosen from this row |
| S18 | An open stream without a word | ssh is silent for an hour, then the host writes, another hour, then the guest: both arrive, no packet meanwhile. The guest's network is away for an hour and the host calls `network.changed` meanwhile: the session goes on. The host's node restarts in the silence: the guest gets an error within 30 s of its `HELLO`; the same with the guest's node. The host's program answers while the host's network is away for 290 s: the guest gets an error within 30 s of the host's `network.changed`, or of the guest's next message, and within 5 minutes without either; in the hour after that the host sends at most three packets on port 1 |

Rows S1–S13 and S15–S18 decide; S14 gives the numbers for the settings of §7.11. Positive
evidence is required for every row that checks an absence (spec §0.8).

# E-13 — Stream plane: test matrix

With spec v0.13 (§7.11, App. C) and ADR-026; rows S1–S14 as in the draft of 2026-12-22,
S15–S18 added on 2026-12-28 and made more precise on that day and the next (S15, S16, S18); the rows of E13.1 at the end on 2026-12-29. The criteria are fixed before the first run and do not change after it without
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

## E13.1 — rows of the crate

Added on 2026-12-29 with the crate, before its first run in CI. `crates/inim-stream`, planes
over a path in memory (`tests/support`), and the formats in `crates/inim-wire`. *Clean*: 1 s
round trip, nothing lost; *usual* and *bad* as above; *slow*: usual with 25 KB/s. The check C1
of `core-evidence.sh` wants every test named here.

| # | Tests | Pass criterion |
|---|---|---|
| M1 | `connects_with_one_packet_each_way_before_the_first_byte`, `the_first_flight_is_one_datagram`, `post_quantum_in_one_packet` | connected after one round trip for the guest; the first flight is one datagram of 1 773 bytes with `X25519MLKEM768` in it; asking again begins nothing |
| M2 (S2) | `another_key_is_refused_on_either_side`, `only_the_key_from_mls_passes`, `no_other_key_exchange`, `no_other_protocol` | another key at either side: both learn that it was the key, and the host never says "connected"; X25519 alone, another application protocol: refused |
| M3 | `each_direction_has_its_own_end`, `a_cut_stream_says_so`, `who_reads_no_more_stops_the_writer`, `an_unread_stream_holds_up_itself_alone`, `sixty_four_streams_and_no_more`, `the_preferred_stream_goes_first`, `what_is_new_is_said_once` | the end of one direction is not that of both; a broken off stream never looks whole; an unread one takes 1 MiB and holds up no other; 64 streams, and a word when there is room again |
| M4 | `two_connections_at_once_do_no_harm`, `a_new_connection_replaces_the_one_before`, `a_profile_has_so_many_connections`, `a_call_without_an_answer_ends_after_a_minute`, `the_last_flight_is_not_waited_for_long`, `and_a_host_that_waits_for_it_does_not_give_up_after_a_minute`, `nothing_older_goes_out_in_its_place`, `what_came_during_the_handshake_is_acknowledged` | §7.11, "When a connection may start", 3 |
| M5 (S8) | `without_a_stream_it_ends_unsaid_after_three_minutes`, `the_last_moment_for_a_new_stream`, `an_open_stream_may_be_silent_for_hours`, `any_word_of_the_contact_counts_for_the_day`, `three_minutes_without_an_answer`, `a_question_without_an_answer_ends_it` | no stream: not a packet, over after 180 s, nothing new after 150 s; an open one: nine hours without a packet, then a byte arrives; a day without a word: over; 180 s without an acknowledgement: over, and not before 178 |
| M6 (S5, S18) | `whoever_started_anew_says_that_it_knows_nothing`, `a_hello_is_a_reason_to_ask_about_an_unused_connection`, `only_who_waits_for_announced_bytes_asks`, `two_who_know_nothing_do_not_talk_about_it` | usual and bad path, either node: the other one knows within two round trips (median) and a minute (worst) of the `HELLO`; without one after a minute if it waits for bytes, and not at all if it does not |
| M7 (S16) | `a_download_goes_on_after_an_outage_that_was_told`, `and_after_one_that_was_not`, `a_word_after_a_silence_is_a_reason_to_ask`, `another_network_is_no_news_for_an_unused_connection`, `a_silent_session_outlasts_a_contact_asleep` | 90 and 150 s: the same connection goes on; told: new bytes after four round trips (median); untold: within 14 s, bad path 20 s (median); an hour asleep, `network.changed` at the other side meanwhile: the first byte after it arrives |
| M8 (S18) | `whoever_waits_for_a_file_learns_that_the_host_gave_up`, `a_guest_who_does_not_ask_is_told_and_then_left_alone`, `a_late_packet_does_not_stop_the_telling`, `the_last_word_becomes_rare_and_ends`, `a_locked_profile_keeps_nothing`, `a_full_window_does_not_hold_back_the_end` | the guest learns it: after `network.changed` or its next message within two round trips (median), without either in the end; at most 8 packets of both in the hour after; a guest who never comes back: at most 34 datagrams in a day, then none |
| M9 | `closing_says_why_and_nothing_else`, `no_text_leaves`, `its_text_goes_nowhere`, `nothing_secret_is_printed`, `nothing_is_kept_for_the_next_call`, `a_closed_connection_does_not_repeat_its_last_flight` | a number, never a text; no ticket and no token from one connection to the next |
| M10 (S9 in part) | `as_fast_as_the_path_and_without_filling_it`, `two_guests_do_not_fill_a_slow_path_either`, `what_the_path_was_is_forgotten`, `five_guests_share_the_lane`, `the_ceilings_hold`, `a_small_request_does_not_wait_for_a_large_one`, `those_who_send_much_share`, `small_ones_are_subtracted`, `one_packet_passes_a_full_window`, `a_round_is_a_round_trip`, `a_pause_is_no_part_of_a_round`, `packets_from_before_do_not_judge_the_path_of_today`, `late_word_of_the_old_way_does_not_measure_the_new_one`, `the_start_ends_when_packets_begin_to_wait`, `one_lucky_round_does_not_make_the_window_small` | good ≥ 300 KB/s, usual ≥ 115, slow ≥ 17 with less than 2.3 s of queue (median); a path that becomes slower or faster is measured anew within a minute; one contact ≤ 262 KiB, five together ≤ 400 KiB in a round trip |
| M11 (S3 in part) | `spoiled_datagrams_change_nothing`, `noise_does_nothing`, `repeated_datagrams_do_nothing_again`, `nothing_longer_than_a_packet_is_answered`, `a_flood_of_calls_costs_one_handshake_a_second` | one datagram in four followed by a spoiled, foreign or old one, from the handshake on: every byte as it was sent, the connection stays; noise: no panic, nearly no answer |
| M12 | `it_opens_only_what_a_plane_allows`, `streams_opened_and_broken_off`, `it_never_reads`, `it_sets_limits_of_its_own` | a contact with the right key and another program: 64 streams, no unidirectional ones, no QUIC datagrams; opened and broken off over and over: never more than 64 at once |
| M13 (S13 in part) | the workflow `inim-stream` | all of these built for Android arm64 (run under qemu) and for Windows (run on Windows); no published vulnerability in `crates/Cargo.lock` |
| W6 | `w6_vectors`, `w6_a_header_in_pieces`, `w6_so_many_entries`, `w6_noise` | the committed vectors are what the code builds, and the Python decoder agrees on each |

## E13.2 — rows of the stand's paths

Added on 2026-12-29 with fork patch `0042`, before its first run in CI. `tests/test-path` in the
fork; TP1–TP7 in both images, TP8–TP10 in the test-hook image over a running router.

| # | What | Pass criterion |
|---|---|---|
| TP1 | The file | every word is read; a word not known, a missing or impossible number: the whole file is refused and what was there stays |
| TP2 | Delay, speed, jitter | 100 messages at once leave one after the other at the speed given; none before one that came earlier, in 21 000 with jitter |
| TP3 | The queue | 3 s at 60 KB/s hold 180 messages of 1 KB and the one on its way, the others are lost |
| TP4 | Loss | 2 %: 1.9 to 2.1 % one by one; 1.75 to 2.25 % in bursts, 18 to 35 at a time |
| TP5 | Tunnels differ, others' traffic, the seed | 1000 tunnels within the factor given, from one end to the other; the speed changes as often and as far as given; the same seed, the same times |
| TP6 | A Java router's rule | nothing waits; of its share everything passes, of twice that 85 to 97 %, of four times 65 to 80 % |
| TP7 | Standing still, away | no longer than given, 5 to 20 % of the messages wait; nothing passes while away |
| TP8 | Without a line for its direction | a tunnel's messages are sent at once |
| TP9 | With one | they come after the delay, in order, at the speed given; the file is read again when it changes; one that is refused or missing changes nothing; the next 4 are lost and no more |
| TP10 | The line out of the router | what is sent waits for what was sent before it |
| V6 | The regular image | no symbol of the hook in it |

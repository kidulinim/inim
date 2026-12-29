#!/bin/sh
# core-evidence.sh — validate and record a build-core run (lane L3) on the
# ci-evidence branch under runs/<sha>/core/<run id>-<attempt>/. Runs from the
# repository root, also on red runs. Never touches main or i2pd-fork/.
#
# "success" is declared only when the logs prove it (the job status alone is
# not trusted, same rule as i2pd-fork/scripts/ci-evidence.sh):
#   C1  test.log: every criteria test of docs/plans/p2-test-matrix.md,
#       docs/plans/e0-test-matrix.md, docs/plans/p3-test-matrix.md and the
#       rows of docs/plans/p4-test-matrix.md that run without the stand (V1,
#       V2, U3, W1 … W5, W9, W10, N1 … N7, T1 … T5, TU1 … TU17, EN1 … EN9, LK1 … LK6,
#       RT1 … RT6, CU1 … CU6, OF1 … OF8, RQ1, RF1, HL1 … HL4, IR1, MG1, MG2,
#       CR1 … CR9, RV1, BF1, BF2, BK1 … BK4, BX1 … BX16, CR10,
#       LN1 … LN4, NB1 … NB10, RU1 … RU6, NU1 … NU13;
#       the rules of TS10, TS17, TS22, SD11: up_without_e3_rule,
#       sends_refused_rule), and of docs/plans/p6-test-matrix.md (AG1 …
#       AG23, ON1 … ON14, EL1 … EL14, AP1 … AP18, OW1 … OW16, SF1 … SF22,
#       MC1 … MC15, RP6 … RP10, ME1 … ME15, TC1 … TC5), and of
#       docs/plans/e13-test-matrix.md (M1 … M12, W6),
#       and ci_the_checks_are_on (docs/plans/ci-seeds.md),
#       is listed as "... ok" (CRITERIA below is generated from those tables;
#       keep them in step; rows blocked upstream are ignored tests and are
#       not listed)
#   C2  test.log: no "FAILED", no "test result: FAILED", and the summed
#       "passed" count is at least MIN_TESTS (a vanished suite cannot pass)
#   C3  clippy.log and fmt.log: no "error" / "warning:" lines
#   C4  msrv job result is success (Rust 1.90 build --locked of the crates
#       without the engine; the workspace itself builds on the MDK tag's 1.97.1)
#   C5  release.log: both binaries carry 0 test-support markers, and
#       inim-node is linked without its feature sim
#   C6  test.log: the K8 skip line is present exactly when the runner is not
#       root (toolchain.txt last line = uid), so the skip is never silent
#   C7  e0-report.txt: the E-0 measurements were written (E0-1a, E0-1b,
#       E0-1c, E0-2a, E0-2b, E0-3, E0-4a, E0-4e PASS, E0-5, E0-6 n=2/32/100;
#       and V8 and V10, whose engine-level harness reports here)
#   C8  p3-report.txt: the Phase 3 measurements were written (one line per
#       row of p3-test-matrix.md that reports, C2 PASS, G0 lines, W3 python
#       ALL OK; and the "N6 sizes", EN1 … EN9, LK1 … LK6, RT1 … RT6,
#       CU1 … CU6, OF1 … OF8, RQ1, RF1, HL1 … HL4, IR1, MG1, MG2,
#       PC4 … PC13, SY1 … SY13, RC1 … RC9, MP1, AA1 … AA6, OB28 … OB30, HL5, HL6,
#       PM1 … PM4, DS1 … DS7, CC1, CC2 (all these and RT6, CU6:
#       p5-test-matrix.md),
#       CR1 … CR10, RV1, BF1, BF2 (python ALL OK), BK1 … BK4 and
#       BX1 … BX16 lines of
#       p4-test-matrix.md WP4,
#       LN1 … LN4 of WP3 patch 2; the DL, OB, FC and EV lines of
#       p5-test-matrix.md; the AG, ON, EL, AP, SF and MC lines of
#       p6-test-matrix.md, among them "AG18 another user: ok", so that this
#       row is never skipped in silence; NK2 … NK15 of e13-node.md)
#   C9  mls-vectors.log: the RFC 9420 interop vectors of the locked OpenMLS
#       revision passed (row X6: "X6 ALL OK n=15", crates/ci/mls-vectors.sh)
#   C10 seeds.txt: every program that test.log names ran with the number of
#       build-core.yml (INIM_SEED, docs/plans/ci-seeds.md), which is `seed` in
#       result.txt
#
# Env: SHA RUN_URL OVERALL S_MSRV S_FMT S_CLIPPY S_TESTS S_MLSV S_RELEASE
#      INIM_SEED [CLONE_URL] [PUSH=0] [GITHUB_RUN_ID] [GITHUB_RUN_ATTEMPT]
set -eu

SHA="${SHA:-$(git rev-parse HEAD)}"
OVERALL="${OVERALL:-unconfirmed}"
RUN_URL="${RUN_URL:-}"
PUSH="${PUSH:-1}"
MIN_TESTS=822
DATE_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

CRITERIA="
ci_the_checks_are_on
c1_c3_passphrase_profile_survives_restart
c4_wrong_passphrase_throttled_and_audited
c5_wrong_method_refused
c6_keyfile_mode
c7_fd_mode
c8_platform_mode
c9_export_confirmation_and_import_rules
c10_idle_lock
c11_init_rules_and_orphan_quarantine
c12_header_db_mismatch
c13_profile_dir_permissions
c14_info_sections
d1_access_control
d2_single_owner
d3_lifecycle_and_restart
d4_keyfile_unattended
d5_fd_mode
d6_sigterm
d7_line_limit
e1_user_path
e2_import
e3_agent_keyfile_profile
e4_stop_frees_the_profile
keystore::tests::passphrase_wrap_round_trip_and_wrong_secret
keystore::tests::header_edits_fail_closed
keystore::tests::protector_cbor_round_trip_and_shape
keystore::tests::kdf_ceiling_enforced
keystore::tests::kek_text_format
keystore::tests::kek_file_permissions
keystore::tests::platform_protector
storage::tests::create_reopen_wrong_key
storage::tests::plaintext_database_refused
storage::tests::corrupted_page_detected
storage::tests::upgrade_on_open
storage::migrations::tests::shipped_list_is_contiguous
storage::migrations::tests::fresh_database_reaches_latest
storage::migrations::tests::upgrade_existing_profile_keeps_data
storage::migrations::tests::failing_migration_rolls_back
storage::migrations::tests::newer_database_refused
storage::migrations::tests::edited_migration_refused
storage::migrations::tests::user_version_mismatch_refused
storage::migrations::tests::gapped_list_refused
identity::tests::nip19_vector_round_trip
identity::tests::npub_never_changes
identity::tests::strict_parser
identity::tests::export_without_identity
identity::tests::tampered_public_key_detected
tests::vectors_round_trip
tests::refusals
keystore::tests::hkdf_db_keys
e0_1a_pins
e0_1b_no_transport_crates
e0_1c_fork_is_the_tag_plus_the_patch
e0_2a_one_to_one
e0_2b_group_invite_remove
e0_2c_identity_binding
e0_3_concurrent_commits_converge
e0_4a_restart_after_ingest_before_projection
e0_4b_crash_after_send_before_freeze
e0_4c_crash_after_freeze_and_send_before_confirm
e0_4d_app_message_frozen_not_sent
e0_4e_sigkill_stress
e0_5_no_nostr_routing_or_urls
e0_6_welcome_sizes
w1_codec
w2_fragments
w3_vectors
w4_decoder_fuzz
link::tests::jitter_within_bounds_and_capped
link::tests::retries_in_send_order_after_silence
b1_event_mapping
b2_size_discipline
b3_allowlist
b4_ack_levels
b5_retry_policy
b7_group_wrap
k1_fetch
k2_per_peer
k3_invalid_refused
k4_consumed
g1_one_to_one
g2_group_lifecycle
g3_fragmented_welcome
g4_superseded_invite_and_rejoin
p1_two_databases
p2_projection
p2_invalidation
p3_own_message_on_losing_branch
c1_restart_boundaries
c2_sigkill_stress
v1_fault_campaign
v1b_fault_campaign_one_side
v2_concurrent_commits
v3_partition_fork_deeper_branch_merges
v5_removed_member_on_a_rival_branch_hears_its_removal
v6_policy_refusal_pauses_commits_and_ends_messages
v7_rejoin_offer_follows_its_author
v8_same_messages_select_the_same_branch
v9_removed_member_gets_the_ack_of_its_regenerated_message
v10_a_member_back_in_an_epoch_it_sent_in_is_heard
v11_forked_member_halts_and_recovers
v12_recovery_refused_for_a_healthy_copy
v13_rejoined_member_gets_what_arrived_while_it_held_the_offer
a_messages_on_both_branches
a_one_message_on_the_tie_break_losing_branch
a_message_on_the_winning_branch_after_the_switch
b_child_commit_before_its_parent
b_child_first_node_timing
control_no_messages
control_healed_before_apply
control_one_message_on_the_tie_break_winning_branch
control_deeper_rival
control_message_on_the_deeper_winning_branch_kept
control_child_before_parent_in_one_pass
control_parent_first_one_at_a_time
control_parent_first_node_timing
partition_fork_with_messages_merges
x1_bip340
x2_marmot_app_event
x3_mdk_vectors
x4_no_relay_list
x5_account_proof_vector
x7_inim_objects_are_marmot_objects
f1_validation
f2_distribution
f3_display
f4_import
keyhelper_vectors
control_frames_match_inimctl
size_is_one_bucket_whatever_the_counts
every_client_and_the_self_entry_open_it_nobody_else
c3_rules
client_list_limits
i2pd_vectors
destination_from_public_parts
remote_ref_is_the_local_destination
keys_compare_and_need_one_x25519_key
roles_and_order
bounds_match_their_crates
debug_prints_no_secret
options_by_role
coordinator_prechecks
small_order_points_are_refused
connect_create_restore_up
order_of_decision_4
send_checks_in_order
outbound_refused_is_e6_or_e2
versions_and_e3
a_refused_leaseset
a3_keys_checked
reconnection_applies_the_desired_state
credentials_set_and_cleared
incoming_datagrams
republished_after_midnight
close_and_timeouts
remote_in_refusals
a_session_the_router_does_not_know
a2_does_not_wait_for_the_router
it_ends_with_the_transport
n1_contact_codec
n2_contact_signatures
n3_contact_vectors
n4_validity
n5_contact_fuzz
n6_invitation_uri
n7_text_rules
en1_one_time_invitation
en2_ask_accept_reject
en3_expired_and_tampered
en4_reuse_after_consumption
en5_replay_and_concurrent_claims
en6_interrupted_enrollment
en7_transport_contract
en8_lane_placement
en9_profile_text_rule
lk1_public_link
lk2_queue_limits
lk3_reject_block_revoke
lk4_revoke_and_expire_link
lk5_interrupted_link
lk6_contract_additions
rt1_rotation_after_enrollment
rt2_full_lane_and_window
rt3_unrotated_bootstrap_expires
rt4_interrupted_rotation
rt5_rotation_rules
cu1_lane_migration
cu2_unknown_destination_intake
cu3_card_update_rules
cu4_migration_interrupted
cu5_busy_lane_and_two_migrations
of1_offers_meet_through_a_relay
of2_ask_never_refuse
of3_lost_relay_and_resend
of4_crash_points
of5_offer_rules
of6_offer_lanes
of7_unanswered_offer_expires
of8_no_answer_to_an_answer
rq1_request_after_e3
rf1_refusals_matched_by_remote
hl1_hello_after_a_start
hl2_reset_on_hello
hl3_hello_brings_the_text
hl4_hello_paced_and_retried
ir1_revoke_invitation
mg1_migration_offers_and_link_requests
mg2_accepted_link_request_replaced
cr1_both_ask_at_once
cr2_asked_while_away
cr3_asking_is_consent
cr4_one_invitation_revoked
cr5_crashes
cr6_links
cr7_random
cr8_request_given_up
cr9_asks_again
rv1_revoked_let_through
cr10_given_up_under_way
cr10_random
netdb::tests::netdb_types
control::tests::netdb_operations
w9_box_record_vectors
w10_records_of_others
nb1_publish
nb2_fetch
nb3_every_end
nb4_no_router
nb5_many_at_once
nb6_side_by_side
nb7_not_well_formed
nb8_the_end
nb9_nothing_shown
nb10_counted_before_told
bf1_request_box_format
bf2_request_box_vectors
bk1_capacity
bk2_a_week_ahead
bk3_refused_and_attacked
bk4_wiped_and_neighbours
bx1_found_by_npub
bx2_live
bx3_never_online_together
bx4_long_records_refused
bx5_refused
bx6_ten_at_once
bx7_attacker
bx8_looking_for_each_other
bx9_readings
bx10_term_and_renewal
bx11_later_versions
bx12_crashes
bx13_away_for_weeks
bx14_asks_again
bx15_limits_and_other_ways
bx16_random
ln1_an_emptied_lane_closes
ln2_closing_time_kept_and_dropped
ln3_cap_and_lane_numbers
ln4_a_lane_freed_by_an_ended_request_closes
up_without_e3_rule
sends_refused_rule
ru1_main_network_config
ru2_test_network_config
ru2_a_port_of_its_own
ru3_refused_options
ru4_backoff_and_leftover
ru5_output_ring
ru6_standing_and_problem
kinds_of_routers
nu1_options
session_option_rules
nu2_lifecycle
nu3_methods_offline
ids_and_npubs_parse_strictly
petnames
nu4_events
event_log_window
nu5_idle_lock
nu6_concurrent_calls
nu7_cli_node_commands
cli_ttl_and_clean
nu8_invite_revoke
nu8_cli_invite_revoke
nu9_idle_lock_waits_for_a_request
nu10_search_and_box_methods
nu11_nu12_request_through_the_box
nu13_cli_search_and_box
dl1_what_the_engine_still_reads
dl2_long_queue_to_an_absent_contact
dl3_restarts_on_the_way
dl4_older_than_the_epochs_kept
dl4_the_author_lags_behind
dl5_behind_a_pending_change
dl6_held_until_the_change_arrives
dl7_never_readable
dl7_held_where_nothing_is_missing
dl7_a_welcome_is_not_held
dl7_a_change_held_is_accepted
dl8_hostile_member
dl9_new_members_do_not_get_older_messages
dl10_reasons
dl11_refused_after_it_was_queued
dl11_written_by_a_member_already_removed
dl11_written_on_a_lost_branch_by_a_member_then_removed
dl12_crashes
dl13_answers_after_a_restart
dl14_sent_again_after_its_branch_lost
dl14_a_branch_that_came_back
dl15_random
dl16_random_with_members_coming_and_going
window_over_the_oldest_not_taken
commits_wait_for_old_messages
a_frame_passed_over_steps_aside
a_change_does_not_wait_for_what_is_held
dl21_a_waiting_node_sleeps
ob1_changes_wait_their_turn
ob2_crashes
ob3_kept_by_the_engine
ob4_an_invitation_waits_for_the_invited
ob5_founded_once
ob6_a_change_withdrawn
ob7_refused_and_lost_changes
ob8_a_removal_that_lost
ob9_a_lost_branch_goes_again
ob10_a_message_withdrawn
ob11_after_a_thousand_lost
ob12_thousands
ob13_an_absent_contact_is_asked
ob14_an_invitation_of_no_use
ob15_alone
ob16_the_engine_fails
ob17_duplicates
ob18_the_removal_failed
ob19_random
ob20_never_settled
ob23_a_key_package_is_offered_once
ob24_not_yet
ob25_a_withdrawn_message_and_the_branches
ob26_looked_at_again
ob26_lost_for_a_good_reason
ob27_an_invitation_to_make_again
bx17_the_first_seconds
ob21_eight_operations_at_a_time
a_peer_that_is_away
withdrawn_while_the_peer_is_away
fc1_added_again
fc2_what_waited
fc3_crash_at_the_closing
fc4_groups_stay
ev2_as_the_state_after_any_crash
ev4_refused_leaves_nothing
ev5_kept_only_as_asked
ev6_own_payloads_are_silent
pc1_the_wait_follows_the_round_trip
pc1_answers_to_a_unit_sent_twice
pc1_two_answers_of_many
pc1_the_window
pc1_overtaken
pc1_overtaken_fragments
pc1_a_way_that_broke
pc1_units_of_before_an_absence
pc1_the_wait_after_an_absence
pc1_what_the_way_needs
pc2_the_pace_over_a_model_of_i2p
pc3_one_ack_for_all
pc3_no_more_than_fit
pc4_no_copies_on_a_slow_way
pc5_catching_up
pc6_nothing_given_up_sooner
pc7_enrollment_over_restarts
pc8_resets_ever_more_seldom
pc9_random_ways
pc10_enrollment_over_a_broken_way
pc11_the_numbers
pc11_the_ways_as_they_were
pc11_info_shows_the_ways
pc12_the_way_is_back
pc12_the_absent_share
pc12_something_new
sy1_the_author_is_gone
sy1_the_author_comes_back
sy2_a_removed_member_learns_of_it
sy2_removed_while_away
sy3_a_split_and_the_way_back
sy3_who_meets_again
sy3_invited_on_the_wrong_side
sy3_and_says_nothing
sy4_withdrawn_is_not_passed_on
sy5_what_it_costs
sy6_far_behind
sy6_one_who_came_later
sy6_too_far_behind
sy7_after_a_start
sy8_what_is_kept
sy8_many_of_one_epoch
sy9_who_may_ask
sy9_promises
sy1_missed_without_knowing
sy1_as_many_but_others
sy2_not_told_too_soon
sy2_not_there_yet
sy3_not_told_too_soon
sy3_a_copy_that_began_there
sy3_none_of_the_other_side
sy3_back_and_behind
sy3_back_without_a_word
sy3_the_invitation_first
sy3_taken_back_meanwhile
sy4_only_ones_own
sy4_what_never_left
sy7_back_without_a_start
sy7_a_held_one
sy9_promises_of_the_only_one
sy10_random_with_one_gone
sy11_refused_by_one
sy12_what_is_older_first
sy12_older_than_where_she_was
sy12_who_can_tell
sy12_two_of_them_by_then
sy12_nobody_can_tell
sy12_a_start_meanwhile
sy13_who_cannot_tell
sy_u1_only_what_differs_is_listed
sy_u2_what_is_asked_for_first
sy_u3_how_many_are_asked
the_epoch_of_an_mls_message
a_door_for_changes
rc1_read
rc2_off_until_said
rc3_for_one_contact
rc4_one_at_a_time
rc5_in_a_group
rc6_crashes
rc7_said_wrongly
rc8_before_the_ack
rc9_forgotten
rc10_read_over_the_api
mp1_a_page_of_messages
w5_read
ob28_told_that_it_waits
ob29_told_that_it_is_taken_back
ob30_taken_back_after_it_failed
aa1_added_again
aa2_he_does_not_want
aa3_he_had_not_removed_her
aa4_crashes_and_starts
aa5_both_ask
aa6_random
aa7_again_over_the_api
hl5_a_lane_that_is_not_open
hl6_hello_when_it_opens
pc13_another_network
pc13_another_network_and_nobody_there
pc13_another_network_from_the_beginning
pm1_another_version
pm2_what_a_hello_says
pm3_a_later_invitation
pm4_a_later_payload
ds1_found_at_the_start
ds2_found_while_it_runs
ds3_not_every_error
ds4_one_group
ds5_one_node
ds6_the_daemon_says_so
ds6_a_call_that_meets_it
ds8_free_at_once
cc1_many_clients
cc2_locked_in_between
kept_and_read_again
what_cannot_be_read_is_off
gt7_words
ds7_looked_at_by_itself
ds7_how_often
gf4_who_looks_later
gf4_an_agent
gf4_a_profile_that_does_not_open
gf4_contacts_list
rp1_the_example
rp2_what_it_answers
rp3_there_and_back
rp4_refused
rp5_not_here
rt6_restart_and_write_before_e3
cu6_a_new_address_behind_a_queue
ag1_tokens
ag1_token_in_the_database
ag1_rights_over_a_restart
ag2_hello
ag3_locked_profile
ag4_method_table
ag4_closed_by_default
ag5_read_scope
ag6_send_scope
ag7_contact_added_again
ag7_two_present_conversations
ag8_rights_end_at_once
ag9_events
ag9_every_type_of_event
ag10_info
ag11_its_own
ag12_auto_accept
ag13_rates
ag13_buckets_and_windows
ag13_node_time
ag13_calls
ag14_audit
ag14_the_last_rows_of_an_agent
ag15_row_before_the_action
ag16_idle_lock
ag16_the_lock_does_not_wait_for_an_agent
ag17_agent_socket_path
ag18_another_user
ag19_connections
ag20_error_numbers
ag21_cli
ag22_existing_profile
ag23_memory_is_closed
on1_same_key_one_message
on1_one_word
on2_another_request_with_the_same_key
on3_a_crash_at_every_step
on3_killed_while_sending
on4_refused_or_stored
on5_equal_texts
on6_a_key_ends
on6_seven_days_to_the_second
on7_withdraw
on8_a_withdrawn_key_is_spent
on8_killed_while_taking_back
on9_an_agents_own
on10_limits_and_audit
on10_what_is_kept_of_a_text
on11_form
on12_cli
on12_no_answer
on13_existing_profile
on14_added_again
on14_met_in_a_group
on14_contacts_list
el1_the_numbers_go_on
el2_killed
el2_how_a_run_ended
el3_after_any_crash
el4_as_it_was_told
el5_thirty_days
el5_gap
el6_a_refused_request
el6_a_deleted_conversation
el7_another_log
el8_while_locked
el8_locked_when_it_is_told
el9_the_last
el10_read_the_lists_again
el10_once_a_minute
el11_a_long_way_back
el12_cli
el12_no_answer_from_one_that_ends
el13_existing_profile
el14_a_node_that_cannot_run
ap1_what_waits
ap1_nothing_happens_before_the_yes
ap2_a_yes
ap3_a_no
ap3_what_is_left
ap4_only_while_the_right_stands
ap5_a_crash_in_a_yes
ap5_killed_at_a_yes
ap6_who_decides
ap7_one_list
ap8_who_hears
ap8_with_the_state
ap9_an_end
ap9_to_the_second
ap10_counted_once
ap10_how_many_wait
ap11_export
ap12_asked_again
ap13_audit
ap14_cli
ap15_existing_profile
ap16_form
ap17_over_a_restart
ap18_long_calls
ap18_the_last_hundred
ap18_how_many_are_known
ap18_with_the_conversation
ap18_a_part_says_so
ow1_what_comes_of_it
ow2_waits_for_the_owner
ow3_added_again
ow3_found_anew
ow4_nothing_is_missed
ow4_the_thread_looks
ow5_what_it_hears
ow6_asking
ow7_accepting_by_itself
ow8_given_and_taken
ow9_existing_profile
ow10_its_own_doing
ow10_another_way
ow10_asking
ow10_when_it_is_over
ow10_who_is_told
ow10_the_owners_contact
ow10_deleted_with_it
ow11_cli
ow11_own_conversations
ow12_asks_again
ow12_who_removed_them
ow12_a_contact_that_comes_back
ow13_crossing
ow13_whose_the_conversation_is
ow14_somebody_else_asks
ow15_both_look
ow16_restarts
sf1_sf2_lines
sf1_no_id_in_the_log
sf1_once_a_minute
sf3_the_version
sf4_the_files
sf4_the_document_is_whole
sf5_parameters
sf5_numbers
sf6_the_check_finds_it
sf6_every_answer
sf6_every_event
sf6_what_waits_is_described
sf6_sf8_the_life_of_a_profile
sf7_what_frozen_means
sf8_for_people
sf9_page_by_page
sf9_while_it_changes
sf9_long_texts
sf10_lists
sf10_long_rows
sf10_places
sf10_more_than_a_page
sf11_one
sf11_one_message
sf12_sent_again
sf13_bytes_of_texts
sf13_bytes_that_wait
sf13_how_long_they_are
sf15_waits_and_works
sf16_while_inimd_comes_and_goes
sf16_a_call_nobody_answers
sf17_tokens
sf18_any_line
sf18_a_line_has_an_end
sf19_calls_after_the_schema
sf20_the_calls
sf20_the_commands
sf20_the_program
sf20_the_units
sf21_the_guide
sf22_cli
rp6_sent_and_shown
rp7_the_key
rp7_what_is_kept
rp8_what_waits
rp9_cli
rp9_what_a_text_answers
rp10_tools
mc1_both_ages
mc2_at_once
mc2_locked
mc3_tools_by_rights
mc4_the_tools
mc4_once_more
mc4_parameters
mc5_quoted
mc6_a_text_in_pieces
mc6_no_such_place
mc6_many_rights
mc6_many_recipients
mc6_sizes
mc7_errors_and_yes
mc8_waits
mc8_waits_here
mc8_nobody_waits
mc9_once_more
mc9_given_up
mc9_once
mc10_which_token
mc10_revoked
mc10_the_same_places
mc11_the_end
mc12_no_network
mc13_the_table
mc13_the_guide
mc13_as_the_instructions_say
mc14_what_belongs_there
mc14_what_hides
mc14_counted
mc14_shown
mc15_noise
me1_who_is_told_of_it
me2_the_types
me3_a_stream
me4_nothing_is_lost
me5_poll
me6_where_it_begins
me7_trouble
me8_it_is_over
me9_many_streams
me10_wrong_requests
me11_heartbeats
me14_a_burst
me15_what_others_here_write
tc1_the_right
tc1_whose_words
tc2_a_change_waits
tc2_who_hears
tc3_what_is_told
tc4_four_a_day
tc5_cli
tc5_words
tc5_what_a_yes_gives_away
connects_with_one_packet_each_way_before_the_first_byte
the_first_flight_is_one_datagram
post_quantum_in_one_packet
another_key_is_refused_on_either_side
only_the_key_from_mls_passes
no_other_key_exchange
no_other_protocol
each_direction_has_its_own_end
a_cut_stream_says_so
who_reads_no_more_stops_the_writer
an_unread_stream_holds_up_itself_alone
sixty_four_streams_and_no_more
the_preferred_stream_goes_first
what_is_new_is_said_once
two_connections_at_once_do_no_harm
a_new_connection_replaces_the_one_before
a_profile_has_so_many_connections
a_call_without_an_answer_ends_after_a_minute
without_a_stream_it_ends_unsaid_after_three_minutes
the_last_moment_for_a_new_stream
an_open_stream_may_be_silent_for_hours
any_word_of_the_contact_counts_for_the_day
three_minutes_without_an_answer
a_question_without_an_answer_ends_it
whoever_started_anew_says_that_it_knows_nothing
a_hello_is_a_reason_to_ask_about_an_unused_connection
only_who_waits_for_announced_bytes_asks
two_who_know_nothing_do_not_talk_about_it
a_download_goes_on_after_an_outage_that_was_told
and_after_one_that_was_not
a_word_after_a_silence_is_a_reason_to_ask
another_network_is_no_news_for_an_unused_connection
a_silent_session_outlasts_a_contact_asleep
whoever_waits_for_a_file_learns_that_the_host_gave_up
a_guest_who_does_not_ask_is_told_and_then_left_alone
a_late_packet_does_not_stop_the_telling
the_last_word_becomes_rare_and_ends
a_locked_profile_keeps_nothing
a_full_window_does_not_hold_back_the_end
closing_says_why_and_nothing_else
no_text_leaves
its_text_goes_nowhere
nothing_secret_is_printed
nothing_is_kept_for_the_next_call
as_fast_as_the_path_and_without_filling_it
two_guests_do_not_fill_a_slow_path_either
what_the_path_was_is_forgotten
five_guests_share_the_lane
the_ceilings_hold
a_small_request_does_not_wait_for_a_large_one
those_who_send_much_share
small_ones_are_subtracted
one_packet_passes_a_full_window
a_round_is_a_round_trip
a_pause_is_no_part_of_a_round
packets_from_before_do_not_judge_the_path_of_today
late_word_of_the_old_way_does_not_measure_the_new_one
the_start_ends_when_packets_begin_to_wait
spoiled_datagrams_change_nothing
noise_does_nothing
repeated_datagrams_do_nothing_again
nothing_longer_than_a_packet_is_answered
the_last_flight_is_not_waited_for_long
and_a_host_that_waits_for_it_does_not_give_up_after_a_minute
nothing_older_goes_out_in_its_place
what_came_during_the_handshake_is_acknowledged
a_closed_connection_does_not_repeat_its_last_flight
one_lucky_round_does_not_make_the_window_small
a_flood_of_calls_costs_one_handshake_a_second
it_opens_only_what_a_plane_allows
streams_opened_and_broken_off
it_never_reads
it_sets_limits_of_its_own
w6_vectors
w6_a_header_in_pieces
w6_so_many_entries
w6_noise
"

overall="$OVERALL"
notes=""
fail() { overall="invalid"; notes="$notes $1"; echo "VALIDATION FAIL: $1" >&2; }

# C1
if [ -f test.log ]; then
  # The harness writes "test <name> ... " and "ok" one after the other, and what a
  # library (SQLCipher) or another process writes to stderr can get in between
  # (run 51775505452): then "ok" stands on a line of its own further down.
  lines=$(awk '
    /^test [^ ]+ \.\.\. / && !/ \.\.\. (ok|FAILED|ignored.*)$/ { name = $2; print; next }
    name != "" && /^ok$/ { print "test " name " ... ok"; name = ""; next }
    /^test / { name = "" }
    { print }' test.log)
  for t in $CRITERIA; do
    printf '%s\n' "$lines" | grep -q -E "^test (.*::)?$t \.\.\. ok$" || fail "C1:$t"
  done
  # C2
  grep -q -E 'FAILED|test result: FAILED' test.log && fail "C2:failed"
  passed=$(grep -E '^test result: ok\.' test.log | sed -E 's/.* ([0-9]+) passed.*/\1/' | awk '{s+=$1} END {print s+0}')
  [ "$passed" -ge "$MIN_TESTS" ] || fail "C2:passed=$passed<$MIN_TESTS"
else
  fail "C1:no-test.log"
  passed=0
fi
# C3
for f in clippy.log fmt.log; do
  [ -f "$f" ] || { fail "C3:no-$f"; continue; }
  grep -q -E '^(error|warning)(\[|:)' "$f" && fail "C3:$f"
done
# C4
[ "${S_MSRV:-not_run}" = success ] || fail "C4:msrv=${S_MSRV:-not_run}"
# C5
if [ -f release.log ]; then
  [ "$(grep -c 'test-support markers: 0$' release.log)" = 2 ] || fail "C5:markers"
  grep -q '^release inim-node with feature sim: 0$' release.log || fail "C5:sim"
else
  fail "C5:no-release.log"
fi
# C7
if [ -f e0-report.txt ]; then
  for m in '^E0-1a ' '^E0-1b ' '^E0-1c ' '^E0-2a ' '^E0-2b ' '^E0-3 ' '^E0-4a ' '^E0-4e .* PASS ' '^E0-5 ' '^E0-6 n=2:' '^E0-6 n=32:' '^E0-6 n=100:' '^V8 ' '^V10 '; do
    grep -q -E "$m" e0-report.txt || fail "C7:$m"
  done
else
  fail "C7:no-e0-report.txt"
fi
# C8
if [ -f p3-report.txt ]; then
  for m in '^W2 ' '^W3 python: ALL OK' '^W4 ' '^B1 ' '^B2 ' '^B3 ' '^B4 ' '^B5 ' '^K1 ' '^K2 ' '^K3 ' '^K4 ' \
           '^G1 ' '^G2 ' '^G3 ' '^G4 ' '^P1 ' '^P2 ' '^P3 ' '^C1 ' '^C2 .* PASS: ' '^V1 20 seeds .*finding 10: ' '^V1b [0-9]+ seeds' '^V2 ' '^V3 [0-9]+ of [0-9]+ runs' '^B7 ' \
           '^V5 ' '^V6 ' '^V7 ' '^V9 ' '^V11 ' '^V12 ' \
           '^X1 ' '^X2 ' '^X3 current-profile' '^X4 ' '^X5 ' '^X7 ' '^F1 ' '^F2 ' '^F3 ' '^F4 ' '^G0 ' \
           '^N6 sizes: ' \
           '^EN1 ' '^EN2 ' '^EN3 ' '^EN4 ' '^EN5 ' '^EN6 ' '^EN7 ' '^EN8 ' '^EN9 ' \
           '^LK1 ' '^LK2 ' '^LK3 ' '^LK4 ' '^LK5 ' '^LK6 ' \
           '^RT1 ' '^RT2 ' '^RT3 ' '^RT4 ' '^RT5 ' '^RT6 ' \
           '^CU1 ' '^CU2 ' '^CU3 ' '^CU4 ' '^CU5 ' '^CU6 ' \
           '^OF1 ' '^OF2 ' '^OF3 ' '^OF4 ' '^OF5 ' '^OF6 ' '^OF7 ' '^OF8 ' \
           '^RQ1 ' '^RF1 ' \
           '^HL1 ' '^HL2 ' '^HL3 ' '^HL4 ' '^IR1 ' '^MG1 ' '^MG2 ' \
           '^CR1 ' '^CR2 ' '^CR3 ' '^CR4 ' '^CR5 ' '^CR6 ' '^CR7 ' \
           '^CR8 ' '^CR9 ' '^CR10 given ' '^CR10 random' '^RV1 ' \
           '^BF1 ' '^BF2 python: ALL OK' '^BK1 ' '^BK2 ' '^BK3 ' '^BK4 ' \
           '^BX1 ' '^BX2 ' '^BX3 ' '^BX4 ' '^BX5 ' '^BX6 ' '^BX7 ' '^BX8 ' \
           '^BX9 ' '^BX10 ' '^BX11 ' '^BX12 ' '^BX13 ' '^BX14 ' '^BX15 ' '^BX16 ' \
           '^LN1 ' '^LN2 ' '^LN3 ' '^LN4 ' \
           '^DL1 ' '^DL2 ' '^DL4 ' '^DL5 ' '^DL6 ' '^DL8 ' '^DL15 ' '^DL16 ' '^DL21 ' \
           '^OB4 ' '^OB11 ' '^OB12 ' '^OB13 ' '^OB19 ' '^OB20 ' '^OB21 ' '^OB23 ' '^OB24 ' '^OB26 ' '^OB27 ' '^BX17 ' \
           '^PC4 ' '^PC5 ' '^PC6 ' '^PC7 ' '^PC8 ' '^PC9 ' '^PC10 ' '^PC11 ' '^PC12 ' '^PC13 ' \
           '^SY1 true: 27 of 27' '^SY1 12 texts' '^SY1 missed .* true' '^SY2 out ' '^SY2 true: removed' '^SY2 true: dave' '^SY3 6 and 6 ' '^SY3 invited .* true' '^SY3 without .* true' \
           '^SY3 a copy that ' '^SY3 three of six ' '^SY3 brought back ' '^SY3 the invitation .* true' '^SY4 of 81 ' '^SY7 a message ' '^SY7 back .* true' '^SY7 carol ' '^SY9 bob, alone' \
           '^SY5 360 ' '^SY6 120 .* true' '^SY6 a change' '^SY8 21 ' '^SY8 700 .* true' '^SY9 .* true' '^SY10 ' '^SY11 ' '^SY12 fourteen ' '^SY12 stopped in epoch 4 ' '^SY12 with nobody .* true' '^SY12 stopped .* true' '^SY13 ' \
           '^RC1 ' '^RC2 ' '^RC3 ' '^RC4 ' '^RC5 ' '^RC6 ' '^RC7 ' '^RC8 ' '^RC9 ' '^MP1 ' '^OB28 ' '^OB29 ' '^OB30 ' \
           '^AA1 ' '^AA2 ' '^AA3 ' '^AA4 ' '^AA5 ' '^AA6 ' '^HL5 ' '^HL6 ' \
           '^PM1 ' '^PM2 ' '^PM3 ' '^PM4 ' '^DS1 ' '^DS2 ' '^DS3 ' '^DS4 ' '^DS5 ' '^DS6 ' '^DS7 ' '^CC1 ' '^CC2 ' \
           '^FC2 ' '^EV2 ' \
           '^AG4 ' '^AG16 ' '^AG17 directories of another user: refused$' '^AG18 another user: ok$' '^AG19 ' \
           '^NK2 ' '^NK3 ' '^NK4 ' '^NK5 ' '^NK6 ' '^NK7 ' '^NK8 ' '^NK9 ' '^NK10 ' '^NK11 ' '^NK12 ' '^NK13 ' '^NK14 ' '^NK15 ' \
           '^ON3 ' '^ON8 ' '^EL2 ' '^AP5 ' '^SF18 ' '^SF19 ' '^MC6 '; do
    grep -q -E "$m" p3-report.txt || fail "C8:$m"
  done
else
  fail "C8:no-p3-report.txt"
fi
# C9
if [ -f mls-vectors.log ]; then
  grep -q -E '^X6 ALL OK n=15$' mls-vectors.log || fail "C9:mls-vectors"
else
  fail "C9:no-mls-vectors.log"
fi
# C10
if [ -n "${INIM_SEED:-}" ] && [ -f seeds.txt ]; then
  without=$(sed -n 's/^ *Running .*(.*\/\([^/]*\))$/\1/p' test.log 2>/dev/null | while read -r p; do
    grep -q "/$p seed=$INIM_SEED " seeds.txt || echo "$p"
  done)
  [ -z "$without" ] || fail "C10:$(echo "$without" | head -n 1)"
else
  fail "C10:no-number"
fi
# C6
uid=$(tail -n 1 toolchain.txt 2>/dev/null || echo unknown)
if [ "$uid" = 0 ]; then
  grep -q 'K8 SKIPPED' test.log 2>/dev/null && fail "C6:skipped-as-root"
else
  grep -q 'K8 SKIPPED' test.log 2>/dev/null || fail "C6:skip-not-reported"
fi

if [ "$OVERALL" = success ] && [ "$overall" = success ]; then
  :
elif [ "$overall" != invalid ]; then
  overall="$OVERALL"
fi

{
  echo "commit: $SHA"
  echo "date_utc: $DATE_UTC"
  echo "workflow: build-core"
  echo "run: $RUN_URL"
  echo "overall: $overall"
  echo "steps: msrv=${S_MSRV:-not_run} fmt=${S_FMT:-not_run} clippy=${S_CLIPPY:-not_run} tests=${S_TESTS:-not_run} mls_vectors=${S_MLSV:-not_run} release=${S_RELEASE:-not_run}"
  echo "tests_passed: $passed"
  echo "seed: ${INIM_SEED:-none}"
  echo "validation:${notes:- C1-C10 ok}"
} > result.txt
cat result.txt

RUN_ID="${GITHUB_RUN_ID:-${RUN_URL##*/}}"
RUN_ATTEMPT="${GITHUB_RUN_ATTEMPT:-1}"
DEST="runs/$SHA/core/${RUN_ID:-local}-$RUN_ATTEMPT"
row="| $SHA | $DATE_UTC | $overall | core:${S_TESTS:-not_run} | job=core$notes | $RUN_URL |"

# the evidence commit's message: one per job run (its DATE_UTC)
EVIDENCE_MSG="evidence: $SHA core $overall ($DATE_UTC)"

publish_once() {
  rm -rf .evidence-workdir
  git init -q .evidence-workdir
  cd .evidence-workdir
  git config user.name "inim-ci"
  git config user.email "ci@inim.local"
  git remote add origin "${CLONE_URL:-$(git -C .. remote get-url origin)}"
  if git fetch -q origin ci-evidence; then
    # an earlier attempt whose push reached GitHub although the client saw
    # an error (run 50369181117, e1/part4): its commit is there, done
    if git log -n 500 --format=%s FETCH_HEAD | grep -Fxq "$EVIDENCE_MSG"; then
      echo "evidence already on ci-evidence (an earlier push went through)" >&2
      return 0
    fi
    git checkout -q -b ci-evidence FETCH_HEAD
  else
    git checkout -q --orphan ci-evidence
  fi
  mkdir -p "$DEST"
  for f in result.txt toolchain.txt test.log seeds.txt clippy.log fmt.log release.log e0-report.txt p3-report.txt mls-vectors.log; do
    [ -f "../$f" ] && cp "../$f" "$DEST/"
  done
  # the msrv job's log (artifact msrv-log, fetched by the workflow)
  for f in msrv-artifact/msrv.log; do
    [ -f "../$f" ] && cp "../$f" "$DEST/msrv.log"
  done
  if ! grep -q '^| commit |' STATUS.md 2>/dev/null; then
    {
      echo '# CI evidence index'
      echo ''
      echo 'Generated by CI (build-i2pd-fork and build-core). To verify any'
      echo 'build/test claim for a commit: read `runs/<sha>/` in this branch.'
      echo ''
      echo '| commit | date_utc | overall | unit_tests | validation | run |'
      echo '|---|---|---|---|---|---|'
    } > STATUS.md
  fi
  { sed -n '1,7p' STATUS.md; echo "$row"; sed -n '8,$p' STATUS.md | head -19; } > STATUS.md.tmp
  mv STATUS.md.tmp STATUS.md
  git add -A
  git commit -q -m "$EVIDENCE_MSG"
  if [ "$PUSH" = 1 ]; then
    # HTTP/1.1: the failed pushes ended in "HTTP/2 stream was not closed cleanly"
    git -c http.version=HTTP/1.1 push -q origin HEAD:ci-evidence
  fi
}

pushed=0
for try in 1 2 3 4 5 6 7 8; do
  if ( publish_once ); then pushed=1; break; fi
  echo "evidence push attempt $try failed -- retrying" >&2
  # jobs of one run push to the same branch: a random part of the wait
  sleep $((try * 5 + $(( $(od -An -N1 -tu1 /dev/urandom | tr -d " ") % 10 ))))
done
rm -rf .evidence-workdir
[ "$pushed" = 1 ] || { echo "evidence NOT recorded" >&2; exit 1; }
[ "$overall" = success ] || exit 1

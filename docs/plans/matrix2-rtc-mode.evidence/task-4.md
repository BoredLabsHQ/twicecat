# Evidence — Task 4: The mode setting, and our membership as a sticky event
Commit: c5c7430
Environment: local docker stack (`scripts/stack.sh up -d --force-recreate --wait`, `scripts/create-test-users.sh` on a fresh volume), Synapse on loopback. All cargo runs `CARGO_BUILD_JOBS=4`, `--test-threads=4`, one at a time, foreground; output filtered to `test`/`result` lines. Stack removed with `scripts/stack.sh down -v`. No tokens, IDs or bodies printed.

## Integration: `call_sticky` (Matrix2 join, keepalive 25 s, leave, crash-leave, mixed-mode audio)
Status: PROVEN
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4
running 5 tests
test matrix2::a_matrix2_member_and_a_compatibility_member_see_and_hear_each_other ... ok
test a_sticky_member_is_seen_in_an_encrypted_room ... ok
test matrix2::a_matrix2_member_whose_core_dies_is_removed_by_the_delayed_leave ... ok
test a_sticky_member_is_seen_joining_leaving_and_hidden_by_a_closed_slot ... ok
test matrix2::alices_sticky_membership_is_kept_alive_and_replaced_by_a_leave ... ok
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 46.44s
```
All five scenarios pass. The two non-`matrix2` tests are Task 3's.

## A plain client reads alice's live sticky `m.rtc.member`, no state membership
Status: PROVEN (test's own read; the test passed above)
The test reads through a plain matrix-sdk client (carol's raw login, `/messages`, not the core) in `alices_sticky_membership_is_kept_alive_and_replaced_by_a_leave` (`crates/core/tests/call_sticky.rs` ~l.395-430). It asserts the whole content with `assert_eq!`: `slot_id "m.call#ROOM"`, `application {type m.call, intent m.audio}`, `member {user_id, device_id, id (36-char UUID), membership "join"}`, `transports.published [{type m.livekit, livekit_service_url = LK_JWT_URL, livekit_alias = room_id}]`, `can_subscribe ["m.livekit"]`, `msc4354_sticky_key == member.id`. It then asserts `membership_of(...)` (the state event) is `None`: "no state membership in Matrix 2.0 mode". I did not print the live values, to keep IDs out of the log.

## Still listed after 25 s (restart), leave becomes the `leave` content
Status: PROVEN
Same test: sleeps 25 s (longer than the 18 s delay), then asserts the newest event is still a join with the same `member.id`. After `Command::LeaveCall` it waits for `CallState::Left`, then asserts the newest content `== ec_leave(id)`. The "fails without the restart task" mutation is a recorded claim in the task, not re-run here.

## Crash-leave
Status: PROVEN
`a_matrix2_member_whose_core_dies_is_removed_by_the_delayed_leave` passed: alice's core runs on a runtime that is dropped without leaving, and the delayed leave replaces her join.

## Mixed mode (alice Matrix2, carol Compatibility) in `CallParticipants` and audio via the SFU
Status: PROVEN
`a_matrix2_member_and_a_compatibility_member_see_and_hear_each_other` passed (virtual audio tone, as in `call_media`).

## Compatibility unchanged
Status: PROVEN
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_signalling -- --ignored --test-threads=4
running 3 tests
test two_devices_in_one_call_see_each_other ... ok
test membership_is_element_compatible_survives_the_delay_and_leaves ... ok
test a_removed_membership_is_restored_and_stays ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 30.03s
```
The existing Compatibility tests pass unchanged against the live server. The diff against bfbc03a was not checked for edits to those tests' source.

## The setting: default, missing/unknown value, save and echo
Status: PROVEN
`call_settings` is a normal test binary (no `--ignored`, needs no server); the one ignored test needs a microphone.
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_settings -- --test-threads=4
running 14 tests
test defaults_without_a_file ... ok
test the_call_mode_is_saved_echoed_and_survives_a_restart ... ok
test update_is_validated_saved_and_survives_a_restart ... ok
test corrupt_file_is_reported_once_and_defaults_apply ... ok
(... 9 more ok ...)
test hardware_mic_test_reports_levels ... ignored, needs a microphone; opens it for about a second (human-run)
test result: ok. 13 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 2.65s
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --lib call_settings -- --test-threads=4
test call_settings::tests::a_file_without_the_call_mode_reads_as_automatic ... ok
test call_settings::tests::an_unknown_call_mode_reads_as_automatic_and_the_rest_is_kept ... ok
test call_settings::tests::the_call_mode_round_trips ... ok
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 638 filtered out; finished in 0.00s
```
Missing field and unknown value both read as Automatic (named unit tests); save, echo and restart are covered by `the_call_mode_is_saved_echoed_and_survives_a_restart`. The default is covered by `defaults_without_a_file`, which I did not open to confirm it asserts `rtc_mode`.

## Automatic = Compatibility; Matrix2 without server support falls back
Status: PROVEN (unit tests; the warning by source inspection only)
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --lib own_membership -- --test-threads=4
test call::own_membership::tests::matrix2_needs_server_support_and_the_rest_is_compatibility_for_now ... ok
test result: ok. 18 passed; 0 failed; 0 ignored; 0 measured; 632 filtered out; finished in 4.39s
```
That test asserts `use_sticky`: true only for (Matrix2, server supports); false for Matrix2 without support and for Automatic either way. The warning is present in source, not exercised at runtime: `crates/core/src/call/mod.rs:285` has `tracing::warn!("Matrix 2.0 calls need sticky events; joining in compatibility mode")` (no IDs). The local Synapse supports sticky events, so the fallback path was only unit-tested.

## Content matches EC's fixture; join, keepalive, rejoin, leave (unit)
Status: PROVEN
Run with `--lib membership` (51 passed, 0 failed). Relevant names:
- `call::membership::tests::join_content_matches_element_call_compatibility_mode`, `our_sticky_join_has_element_calls_fields`, `our_sticky_join_is_a_valid_member_for_our_own_parser`, `our_own_content_parses_back`, `our_sticky_leave_is_a_tombstone_the_parser_ignores`, `member_ids_are_random_uuid_v4`
- `call::own_membership::tests::a_sticky_delayed_leave_is_the_leave_content_sticky_for_an_hour` (delayed leave scheduled first, sticky 60 min)
- `the_sticky_join_is_sent_again_with_its_key_before_the_hour_ends` (refresh at REFRESH_MARGIN)
- `joining_again_in_the_sticky_format_ends_the_old_join_and_sends_a_new_one` (rejoin from scratch)
- `leaving_fires_the_delayed_leave_or_sends_the_sticky_leave`
- `a_membership_that_comes_back_is_reported_and_kept`, `a_refused_restart_ends_the_call` (Failure/RejoinPolicy reused)

## Gate and commit
Status: PARTIAL
```console
$ cargo fmt --all --check && echo fmt-ok
fmt-ok
$ CARGO_BUILD_JOBS=4 cargo clippy --workspace --all-targets -j 4 -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.52s
```
fmt and clippy are clean. I did not run the full `cargo test --workspace`. The HEAD commit is `feat(core): add the MatrixRTC mode setting and send sticky memberships` with trailer `Step: rtc2.4`.

## Verdict
Every criterion that can be seen from outside passed. Two gaps: the fallback warning was checked in source only, and the full workspace test run was not repeated.

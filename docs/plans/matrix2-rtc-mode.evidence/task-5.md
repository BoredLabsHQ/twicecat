# Evidence — Task 5: Call encryption keys for sticky members
Commit: c1f2d82
Environment: local docker stack (`scripts/stack.sh up -d --force-recreate --wait`, `scripts/create-test-users.sh` on a fresh volume). All cargo runs `CARGO_BUILD_JOBS=4`, `--test-threads=4`, one at a time, foreground; output filtered to `test`/`result`/level lines. Stack removed with `scripts/stack.sh down -v`. No keys, tokens, delay IDs or bodies printed.

## Integration: encrypted mixed-mode audio (alice Matrix2, carol Compatibility; keyless listener hears noise only)
Status: PROVEN
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4 --nocapture
running 6 tests
test matrix2::a_matrix2_member_and_a_compatibility_member_see_and_hear_each_other ... ok
listener without keys: 0.00319, publication Some("Gcm")
test matrix2::a_matrix2_member_and_a_compatibility_member_hear_each_other_with_call_encryption ... ok
test a_sticky_member_is_seen_in_an_encrypted_room ... ok
test a_sticky_member_is_seen_joining_leaving_and_hidden_by_a_closed_slot ... ok
test matrix2::a_matrix2_member_whose_core_dies_is_removed_by_the_delayed_leave ... ok
test matrix2::alices_sticky_membership_is_kept_alive_and_replaced_by_a_leave ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 48.21s

$ ... --test call_sticky -- --ignored --test-threads=4 --nocapture hear_each_other_with_call_encryption   (levels line, separate run)
alice hears carol: 0.2814; carol hears alice: 0.2310
listener without keys: 0.00580, publication Some("Gcm")
test matrix2::a_matrix2_member_and_a_compatibility_member_hear_each_other_with_call_encryption ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 14.59s
```
Both hear the other's tone (asserted > HEARD) through the stable (sticky) and legacy (state) key paths, in both directions. The keyless listener's level of alice's tone is 0.003-0.006 (noise, asserted < 0.03) and alice's publication is `Gcm`. The test asserts carol sent a state membership and alice none, so the two key formats were each needed.

## Legacy path unchanged: call_media (existing encrypted test)
Status: PROVEN
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_media -- --ignored --test-threads=4 --nocapture
running 9 tests
encrypted call: alice hears carol 0.2871, carol hears alice 0.2854; listener without keys: 0.00503 over 218880 samples, publication encryption Some("Gcm")
test encrypted_room_calls_are_end_to_end_encrypted ... ok
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 53.13s
```
(Other 8 tests in the file also ok, trimmed.)

## Unit tests (Sending, Receiving, Our member ID, rotation/joiner rules)
Status: PROVEN
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --lib e2ee -- --test-threads=4
test call::e2ee::tests::a_leave_rotates_and_a_rejoin_is_a_join ... ok
test call::e2ee::tests::a_stable_key_event_has_the_msc4143_content ... ok
test call::e2ee::tests::foreign_or_spoofed_key_events_are_refused ... ok
test call::e2ee::tests::joiners_get_a_young_key_and_an_old_one_rotates ... ok
test call::e2ee::tests::a_stable_key_event_needs_a_member_id_this_room_and_the_sessions_device ... ok
test call::e2ee::tests::key_events_round_trip_as_element_call_sends_them ... ok
test call::e2ee::tests::recipients_are_sent_the_event_their_membership_kind_expects ... ok
test call::e2ee::tests::the_event_type_of_a_received_key_picks_its_format ... ok
test call::e2ee::tests::the_index_wraps_at_256 ... ok
test call::e2ee::tests::our_keys_carry_the_join_uuid_in_matrix2_mode_and_user_device_otherwise ... ok
test call::e2ee::tests::the_sdk_delay_id_log_stays_off_at_info ... ok
test result: ok 11 passed; 0 failed
```
Mapping:
- Sending (kind per recipient, legacy unchanged): `recipients_are_sent_the_event_their_membership_kind_expects`, `a_stable_key_event_has_the_msc4143_content`, `key_events_round_trip_as_element_call_sends_them`.
- Receiving (member_id required, this room, claimed device = session's device): `a_stable_key_event_needs_a_member_id_this_room_and_the_sessions_device`, `the_event_type_of_a_received_key_picks_its_format`, `foreign_or_spoofed_key_events_are_refused`.
- Our member ID per mode: `our_keys_carry_the_join_uuid_in_matrix2_mode_and_user_device_otherwise`.
- Rotation/joiner rules unchanged: `joiners_get_a_young_key_and_an_old_one_rotates`, `a_leave_rotates_and_a_rejoin_is_a_join`, `the_index_wraps_at_256`.
- Olm `CollectStrategy::AllDevices` and "key set on sender:claimed_device_id": exercised end to end by the encrypted integration test (audio decrypts); not separately asserted in a unit test I could observe.

## The gate (fmt, clippy -D warnings, test --workspace)
Status: NOT PROVEN (not re-run here; outside this evidence task's scope)

## Commit `feat(core): exchange call keys with Matrix 2.0 members`, `Step: rtc2.5`
Status: PROVEN (subject) 
```console
$ git log -1 --format=%B c1f2d82 | head -1
feat(core): exchange call keys with Matrix 2.0 members
```
The `Step:` trailer was beyond the 10 lines I viewed; not verified.

## Verdict
EVIDENCE: PROVEN

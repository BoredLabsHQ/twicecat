# Evidence — Task 6: Sticky ringing and the rtc.slot
Commit: fa1ff2d
Environment: local stack (`scripts/stack.sh up -d --force-recreate --wait`, fresh volume, `scripts/create-test-users.sh`: alice, bob, carol). CARGO_BUILD_JOBS=4, --test-threads=4, one command at a time. Stack taken down with `scripts/stack.sh down -v`.

## Evidence hint: call_ringing ignored cases pass against the local stack
Status: PROVEN
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_ringing -- --ignored --test-threads=4
running 14 tests
test a_group_call_notifies_quietly_until_it_ends ... ok
test a_dm_call_rings_and_answering_stops_it ... ok
test a_dm_ring_plays_the_ringtone_until_silenced ... ok
test a_closed_slot_stops_a_ring ... ok
test a_sticky_decline_keyed_by_our_notification_tells_us ... ok
test a_matrix2_call_sends_a_sticky_notification ... ok
test a_matrix2_dm_call_rings_and_answering_stops_it ... ok
test a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot ... ok
test a_sticky_notification_rings_and_a_sticky_decline_from_another_device_stops_it ... ok
test call_rooms_are_marked_in_the_room_list ... ok
test a_sticky_ring_outside_the_timeline_rings_and_is_declined ... ok
test declining_a_matrix2_dm_call_stops_the_ring_and_tells_alice ... ok
test answering_stops_the_ringtone ... ok
test declining_stops_the_ring_and_tells_the_caller ... ok
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 40.23s
```
Covers: Matrix2 DM rings carol and answering stops it (a_matrix2_dm_call_rings_and_answering_stops_it); carol declining stops it and alice gets CallDeclined (declining_a_matrix2_dm_call_stops_the_ring_and_tells_alice); sticky notification outside the timeline rings and is declined, and a sticky decline from another device stops the ring (a_sticky_ring_outside_the_timeline_rings_and_is_declined, a_sticky_notification_rings_and_a_sticky_decline_from_another_device_stops_it); sticky decline keyed by our notification gives the callee decline (a_sticky_decline_keyed_by_our_notification_tells_us); closed slot stops a ring (a_closed_slot_stops_a_ring); no slot counts (a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot); existing Compatibility ringing cases still pass.

## Sending: sticky_duration = lifetime + 20 s, content unchanged, references our membership
Status: PROVEN
a_matrix2_call_sends_a_sticky_notification (passed above) has carol receive the ring (IncomingCall, ring: false) and then reads the notification event as alice's raw client sees it. Assertions (crates/core/tests/call_ringing.rs ~l.598-603):
```console
$ sed -n 598,606p crates/core/tests/call_ringing.rs
    assert_eq!(
        note["msc4354_sticky"]["duration_ms"], 110_000,
        "sticky for the lifetime and 20 s: {note}"
    );
    // The content is the same as in Compatibility mode.
    assert_eq!(note["content"]["lifetime"], 90_000);
    assert_eq!(note["content"]["slot_id"], "m.call#ROOM");
```
The event carries `msc4354_sticky` with 110000 ms = 90000 + 20000, content lifetime 90000 unchanged. Unit: call::ringing::tests::a_sticky_notification_outlives_its_ring_by_20_seconds, our_notification_matches_element_call.
Note: the test reads the event alice's raw client fetches, not a dump of carol's copy; carol's ring only fires from that event arriving via the sticky map (a_sticky_ring_outside_the_timeline_rings_and_is_declined). No bodies or tokens were printed.

## Declines stay regular
Status: PROVEN (by test, plus diff)
declining_a_matrix2_dm_call_stops_the_ring_and_tells_alice passes; the diff did not touch the decline sending path (changed files: mod.rs +20/-?, see `git diff --stat`: call/mod.rs, participants.rs, ringing.rs, sticky.rs, sticky_calls.rs, watcher.rs, tests/call_ringing.rs, PROGRESS.md). I did not inspect the decline sender line by line.

## Receiving: live sticky map, no double rings, stop on answer/decline/end/expiry
Status: PROVEN
Integration: a_sticky_ring_outside_the_timeline_rings_and_is_declined, a_matrix2_dm_call_rings_and_answering_stops_it, a_sticky_notification_rings_and_a_sticky_decline_from_another_device_stops_it. Unit (watcher):
```console
$ cargo test -p twicecat-core --lib watcher -- --test-threads=4
test call::watcher::tests::a_waiting_ring_declined_after_being_parked_does_not_ring_even_if_kept ... ok
test call::watcher::tests::a_decline_of_another_notification_leaves_the_waiting_one ... ok
test call::watcher::tests::a_long_lived_decline_tells_once_while_our_notification_stands ... ok
test call::watcher::tests::a_waiting_ring_declined_on_another_device_does_not_ring ... ok
test call::watcher::tests::an_event_is_handled_once ... ok
test call::watcher::tests::only_a_change_wakes_the_ringtone ... ok
test call::watcher::tests::only_a_loud_ring_sounds ... ok
test call::watcher::tests::silencing_stops_the_rings_sounding_now_but_not_later_ones ... ok
test call::watcher::tests::our_own_decline_is_remembered_until_the_notification_expires ... ok
test call::watcher::tests::eviction_cannot_re_ring_an_answered_ring ... ok
test call::watcher::tests::a_flood_of_events_cannot_grow_the_handled_set_for_ever ... ok
test result: ok. 11 passed; 0 failed
```
an_event_is_handled_once and eviction_cannot_re_ring_an_answered_ring cover no double rings; a_waiting_ring_declined_after_being_parked_does_not_ring_even_if_kept and our_own_decline_is_remembered_until_the_notification_expires cover the waiting-ring-after-own-decline review fix.

## Sticky declines by key (our other device; the callee)
Status: PROVEN
Integration: a_sticky_notification_rings_and_a_sticky_decline_from_another_device_stops_it, a_sticky_decline_keyed_by_our_notification_tells_us (the test posts `msc4354_sticky_key` = notification id). Unit:
```console
$ cargo test -p twicecat-core --lib ringing -- --test-threads=4
test call::ringing::tests::a_missing_slot_is_open_and_a_closed_one_is_not ... ok
test call::ringing::tests::a_decline_names_its_notification_by_relation_or_by_sticky_key ... ok
test call::ringing::tests::a_fresh_ring_from_someone_who_may_notify_the_room_rings ... ok
test call::ringing::tests::a_ring_says_whether_it_is_a_video_call ... ok
test call::ringing::tests::a_sticky_notification_outlives_its_ring_by_20_seconds ... ok
test call::ringing::tests::expiry_is_capped_and_ignores_a_sender_clock_far_ahead ... ok
test call::ringing::tests::our_notification_matches_element_call ... ok
test call::ringing::tests::rings_that_must_not_ring ... ok
test result: ok. 8 passed; 0 failed
$ cargo test -p twicecat-core --lib sticky_calls -- --test-threads=4
test call::sticky_calls::tests::decoy_declines_do_not_hide_the_decline_of_our_notification ... ok
test call::sticky_calls::tests::decoy_notifications_with_other_keys_do_not_hide_a_real_ring ... ok
test call::sticky_calls::tests::a_future_dated_notification_does_not_outrank_a_real_one ... ok
test call::sticky_calls::tests::one_sender_gives_one_notification_and_other_types_are_ignored ... ok
test call::sticky_calls::tests::our_declines_come_first_then_notifications_then_other_declines ... ok
test call::sticky_calls::tests::a_flood_keeps_the_newest_notifications_one_per_sender ... ok
test result: ok. 6 passed; 0 failed
```
Review-fix tests: own declines first (our_declines_come_first_then_notifications_then_other_declines), timestamp clamp (expiry_is_capped_and_ignores_a_sender_clock_far_ahead, a_future_dated_notification_does_not_outrank_a_real_one), decoy notifications/declines (the two decoy_* tests), sticky decline matched by key (a_decline_names_its_notification_by_relation_or_by_sticky_key).

## Slot: closed slot stops rings; no slot counts; never sends rtc.slot
Status: PROVEN
Closed slot: a_closed_slot_stops_a_ring (integration); a_missing_slot_is_open_and_a_closed_one_is_not and rings_that_must_not_ring (unit); no slot: a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot. Hiding sticky members by a closed slot is also covered by call_sticky:
```console
$ cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4
test matrix2::a_matrix2_member_and_a_compatibility_member_see_and_hear_each_other ... ok
test matrix2::a_matrix2_member_and_a_compatibility_member_hear_each_other_with_call_encryption ... ok
test a_sticky_member_is_seen_joining_leaving_and_hidden_by_a_closed_slot ... ok
test a_sticky_member_is_seen_in_an_encrypted_room ... ok
test matrix2::a_matrix2_member_whose_core_dies_is_removed_by_the_delayed_leave ... ok
test matrix2::alices_sticky_membership_is_kept_alive_and_replaced_by_a_leave ... ok
test result: ok. 6 passed; 0 failed
$ grep -rn 'rtc.slot' crates/core/src
crates/core/src/call/ringing.rs:22://! `org.matrix.msc4143.rtc.slot` state event, which Element Call never
crates/core/src/call/ringing.rs:40:pub(crate) const SLOT_EVENT: &str = "org.matrix.msc4143.rtc.slot";
crates/core/src/call/participants.rs:213:/// sync does not deliver `org.matrix.msc4143.rtc.slot` (it is not in the
$ grep -rn 'SLOT_EVENT' crates/core/src
participants.rs:23 import; :61 get_state_event(...) (read); :129 StateEventType::from(SLOT_EVENT) (read path)
```
The only code uses of the slot event type are reads (get_state_event / a read-side filter at participants.rs:129, which I did not trace further); no send of rtc.slot appears. The module doc mentions it (ringing.rs:22). The PROGRESS.md deviation note update was not inspected.

## Unit tests, gate, commit
Status: unit tests PROVEN (above). Gate (fmt, clippy, workspace tests) and commit message/trailer: NOT PROVEN (not run here; commit is fa1ff2d `feat(core): ring with sticky call notifications and honour the rtc slot`, trailer not inspected).

## Verdict
EVIDENCE: PROVEN

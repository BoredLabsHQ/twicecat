# Evidence — matrix2-rtc-mode, whole feature
Commit: 3f7f8fc (3f7f8fca34d8fa2858d7521baf82f47875c76287), branch feat/matrix2-rtc-mode
Environment: local docker stack (`scripts/stack.sh up -d --force-recreate --wait`, `scripts/create-test-users.sh`), CARGO_BUILD_JOBS=4, --test-threads=4, one command at a time. No tokens, delay IDs or message bodies recorded. Stack brought down with `scripts/stack.sh down -v`.

## 1. Gate at HEAD
Status: PROVEN
```console
$ CARGO_BUILD_JOBS=4 cargo fmt --all --check
exit=0
$ CARGO_BUILD_JOBS=4 cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.56s
exit=0
$ CARGO_BUILD_JOBS=4 cargo test --workspace -- --test-threads=4
exit=0   (61 "test result: ok" lines, 0 "FAILED"; e.g. 1352 passed lib, 670 passed, 135 passed)
$ scripts/check-app-deps.sh        -> exit=0
$ scripts/check-core-api.sh        -> exit=0
$ scripts/integration-groups.sh --check
groups ok: 29 binaries in 5 groups
```

## 2. SDK 0.20.0 with unstable-msc4354
Status: PROVEN
```console
$ grep -n -A1 'name = "matrix-sdk"' Cargo.lock
4388:name = "matrix-sdk"
4389-version = "0.20.0"
$ grep -n 'matrix-sdk\|msc4354' crates/core/Cargo.toml
19:matrix-sdk = { version = "0.20.0", features = [..., "unstable-msc4354"] }
20:matrix-sdk-ui = { version = "0.20.0", features = ["unstable-msc4354"] }
```

## 3. Fresh stack, live suites (each `-- --ignored --test-threads=4`, in order; no failures, no re-runs needed)
Status: PROVEN

### rtc_stack: the server supports it
```console
$ cargo test -p twicecat-core --test rtc_stack -- --ignored --test-threads=4
test homeserver_advertises_sticky_events ... ok
test rtc_transports_point_at_the_local_jwt_service ... ok
test openid_token_buys_a_livekit_jwt_that_connects ... ok
test sticky_delayed_event_can_be_restarted ... ok
test delayed_state_event_is_sent_by_the_server ... ok
test result: ok. 5 passed; 0 failed
```

### call_settings: the user picks a mode (saved and restored)
```console
$ cargo test -p twicecat-core --test call_settings -- --ignored --test-threads=4
test hardware_mic_test_reports_levels ... ok
test result: ok. 1 passed; 0 failed; 13 filtered out
```
Note: `--ignored` selects only the human-run mic test here. The rtc_mode test is not ignored, so I also ran the suite plainly:
```console
$ cargo test -p twicecat-core --test call_settings -- --test-threads=4
test the_call_mode_is_saved_echoed_and_survives_a_restart ... ok
(13 passed; 0 failed; 1 ignored: the mic test, needs a microphone)
```

### call_sticky: the call joins in that mode; the EC member is seen and heard
```console
$ cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4
test automatic::reports_that_the_server_supports_matrix2_after_login ... ok
test automatic::joins_in_compatibility_in_an_empty_room ... ok
test automatic::joins_in_compatibility_when_the_other_member_is_a_state_member ... ok
test automatic::joins_in_matrix2_when_the_other_member_is_sticky ... ok
test a_sticky_member_is_seen_joining_leaving_and_hidden_by_a_closed_slot ... ok
test a_sticky_member_is_seen_in_an_encrypted_room ... ok
test matrix2::alices_sticky_membership_is_kept_alive_and_replaced_by_a_leave ... ok
test matrix2::a_matrix2_member_whose_core_dies_is_removed_by_the_delayed_leave ... ok
test matrix2::alice_and_a_simulated_element_call_member_hear_each_other ... ok
test matrix2::alice_and_a_simulated_element_call_member_hear_each_other_with_call_encryption ... ok
test matrix2::a_matrix2_member_and_a_compatibility_member_see_and_hear_each_other ... ok
test matrix2::a_matrix2_member_and_a_compatibility_member_hear_each_other_with_call_encryption ... ok
test result: ok. 12 passed; 0 failed; 0 ignored; 13 total minus 1 filtered
```
Tone levels (separate run of the two EC tests with `--nocapture`, 2 passed):
```
alice hears Element Call's carol (encrypted: false): 0.2997
alice hears Element Call's carol (encrypted: true): 0.2998
```
Both well above silence, so the simulated Element Call Matrix 2.0 member is heard, plain and with call encryption.

### call_ringing: rings work
```console
$ cargo test -p twicecat-core --test call_ringing -- --ignored --test-threads=4
test a_matrix2_call_sends_a_sticky_notification ... ok
test a_matrix2_dm_call_rings_and_answering_stops_it ... ok
test a_sticky_notification_rings_and_a_sticky_decline_from_another_device_stops_it ... ok
test a_sticky_decline_keyed_by_our_notification_tells_us ... ok
test a_sticky_ring_outside_the_timeline_rings_and_is_declined ... ok
test a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot ... ok
test declining_a_matrix2_dm_call_stops_the_ring_and_tells_alice ... ok
test a_closed_slot_stops_a_ring ... ok
(+ 6 legacy ring tests, all ok)
test result: ok. 14 passed; 0 failed
```
The known-flaky tests (`a_sticky_member_is_seen_in_an_encrypted_room`, `a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot`) passed first time.

User-level story, in order: `homeserver_advertises_sticky_events` (server supports it) -> `the_call_mode_is_saved_echoed_and_survives_a_restart` and `automatic::reports_that_the_server_supports_matrix2_after_login` (user picks a mode / Automatic) -> `automatic::joins_in_matrix2_when_the_other_member_is_sticky`, `automatic::joins_in_compatibility_in_an_empty_room`, `alices_sticky_membership_is_kept_alive_and_replaced_by_a_leave` (joins in that mode) -> `alice_and_a_simulated_element_call_member_hear_each_other[_with_call_encryption]`, `a_sticky_member_is_seen_in_an_encrypted_room` (EC member seen and heard) -> `a_matrix2_dm_call_rings_and_answering_stops_it`, `declining_a_matrix2_dm_call_stops_the_ring_and_tells_alice`, `a_sticky_ring_outside_the_timeline_rings_and_is_declined` (rings).

## 4. App side: Call mode page
Status: PROVEN (logic); rendering is human-checked
```console
$ cargo test -p twicecat-app call_mode -- --test-threads=4
test audio_settings::tests::pages::the_call_mode_is_kept_for_a_rejoin_of_the_same_room ... ok
test audio_settings::tests::pages::the_call_mode_ends_with_a_switch_to_another_room ... ok
test audio_settings::tests::pages::the_call_mode_line_follows_the_call ... ok
test audio_settings::tests::pages::choosing_a_call_mode_sends_only_that_field ... ok
test audio_settings::tests::pages::the_call_mode_page_sits_between_announce_and_diagnostics ... ok
test result: ok. 5 passed; 0 failed
```
Gallery shots (not regenerated here): `TWICECAT_GALLERY_DIR=target/ui-gallery TWICECAT_GALLERY_ONLY=settings-audio-call-mode cargo test -p twicecat-app --test ui_gallery -- --ignored`.

## 5. Human checklist (PROGRESS.md, "matrix2-rtc-mode human checkpoint"; all unticked, NOT PROVEN here)
Status: NOT PROVEN (needs real Element Call, a real SFU, a display, ears)
- [ ] Compare a captured Element Call `m.rtc.member` event with `crates/core/tests/fixtures/ec_rtc_member_join.json` ...
- [ ] Twicecat and Element Call see and hear each other (plain and encrypted room, both directions; encrypted includes the stable `m.rtc.encryption_key` ...).
- [ ] A ring from each side rings the other (DM; answer and decline each way).
- [ ] A Twicecat crash removes it from Element Call within about 20 s (plain room; in an encrypted room it stays until the sticky hour ends, D8).
- [ ] In a mixed room (Element Call in Compatibility mode, Element Call in Matrix 2.0 mode, and Twicecat), Twicecat lists everyone.
- [ ] Each "Call mode" choice behaves as its note says (Automatic, Compatibility, Matrix 2.0; Matrix 2.0 greyed out against a server without sticky events).
- [ ] Check whether the bundled Element Web v1.12.33 embeds an Element Call with Matrix 2.0 (and which format).
- [ ] Approve the API additions (`RtcModeChoice`, `AudioSettings.rtc_mode`, `RtcMode`, `CoreEvent::CallModeSupport`, `CoreEvent::CallMode`).
- [ ] Task 8 rendering: the "Call mode" page in light and dark themes; disabled "Matrix 2.0" and its note; call bar settings button; the "This call uses" line; the choice survives a restart.
- [ ] Task 1: OAuth identity reset; stale `deny.toml` ignores; lockfile moves. Task 2: `shellcheck dev/synapse/start.sh`. Review Task 3-7 open items. File the D3 follow-up issue (filed later as #115).

## Verdict
EVIDENCE: PROVEN (everything observable from outside this environment; the checklist above is human-only)

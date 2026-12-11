# Evidence — Task 3: Read sticky `m.rtc.member` memberships
Commit: 8994104
Environment: local docker stack (`scripts/stack.sh up -d --force-recreate --wait`, then `scripts/create-test-users.sh` on a fresh volume). Synapse on loopback; `TWICECAT_DEV_ALLOW_LOCAL_SFU=1` comes from `.cargo/config.toml`. All cargo runs: `CARGO_BUILD_JOBS=4`, `--test-threads=4`, one at a time, foreground. Output trimmed to test result lines. Stack removed with `scripts/stack.sh down -v` at the end. Approved deviation: the `ParticipantId` is `user:device`, not `member.id`.

## Integration test `call_sticky.rs` (participants with carol, ActiveCall 2, leave, closed slot, encrypted room)
Status: PROVEN

```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4
running 2 tests
test a_sticky_member_is_seen_joining_leaving_and_hidden_by_a_closed_slot ... ok
test a_sticky_member_is_seen_in_an_encrypted_room ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 35.23s
```
Both variants (plain and encrypted room) pass. The shared body (`crates/core/tests/call_sticky.rs`, `element_call_member_is_seen`) waits for `participants.len()==2 && active_call==Some(2)` after carol's sticky join, then for 1 after her sticky leave content, then hides her with `rtc.slot` closed and restores her with it open.

## Participant ID alice sees for carol (approved deviation)
Status: PROVEN (by the test's assertion; the test passed above)

```console
$ grep -n "carol.id.as_str" crates/core/tests/call_sticky.rs
    assert_eq!(carol.id.as_str(), format!("{carol_id}:{carol_device}"));
```
The ID is `<carol user id>:<carol device id>` (backend identity), not the sent member UUID `5c1f3f0e-...`. I did not print the runtime value, to keep IDs out of logs.

## Parsing and parser unit tests
Status: PROVEN

```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --lib -- call:: --test-threads=4
test call::membership::tests::element_calls_sticky_join_parses ... ok
test call::membership::tests::invalid_sticky_memberships_are_ignored ... ok
test call::membership::tests::a_url_only_transport_is_a_member_without_an_sfu_we_can_use ... ok
test call::membership::tests::the_stable_livekit_transport_wins_over_the_legacy_one ... ok
test call::membership::tests::a_sender_keeps_only_its_oldest_sticky_devices ... ok
test call::membership::tests::one_sender_cannot_take_the_remote_sfu_slots_by_backdating ... ok
test result: ok. 124 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 4.34s
```
Mapping: EC fixture (`tests/fixtures/ec_rtc_member_join.json`) -> `element_calls_sticky_join_parses`; leave / wrong slot / user_id != sender / missing sticky key -> `invalid_sticky_memberships_are_ignored`; url-only -> `a_url_only_transport_...`; `m.livekit` over `livekit` -> `the_stable_livekit_transport_wins_over_the_legacy_one`. (I did not separately inspect that each rejected case sits inside `invalid_sticky_memberships_are_ignored`; the mapping is by test name.)

## Merging (pure function)
Status: PROVEN

```console
test call::membership::tests::merging_puts_sticky_first_per_device_and_oldest_first ... ok
test call::membership::tests::a_closed_slot_or_a_sender_who_left_hides_sticky_members_only ... ok
test call::ringing::tests::a_missing_slot_is_open_and_a_closed_one_is_not ... ok
```
One entry per device with sticky first and oldest first; a closed slot or a sender who is not joined drops sticky entries only. The slot check is shared with `ringing`. The end-to-end closed-slot behaviour is shown in the integration test above.

## Wake-ups (`watch_participants` on `sticky_events().subscribe()`, re-read after `Lagged`; `CallWatch` counts sticky members)
Status: PROVEN (behaviour) / code located

```console
$ grep -n "Lagged\|sticky_events()" crates/core/src/call/participants.rs crates/core/src/call/sticky.rs
crates/core/src/call/participants.rs:345:    let mut sticky = room.sticky_events().subscribe();
crates/core/src/call/participants.rs:420:                    Err(broadcast::error::RecvError::Lagged(_)) => {}
crates/core/src/call/sticky.rs:244:                Err(TryRecvError::Lagged(_)) => rescan_all = true,
```
The participants and the `ActiveCall { participants: 2 }` count update from carol's sticky events in `call_sticky`. The `Lagged` and 2 s recheck paths are not forced from outside (NOT PROVEN beyond code location and unit tests in `call::sticky::tests`, which pass).

## `call_signalling` and `call_ringing` still pass; `call_media` (multi-SFU with the dev flag)
Status: PROVEN

```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_signalling -- --ignored --test-threads=4
test result: ok. 3 passed; 0 failed; ... finished in 29.49s
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_ringing -- --ignored --test-threads=4
test result: ok. 6 passed; 0 failed; ... finished in 18.50s
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_media -- --ignored --test-threads=4
test members_on_different_sfus_hear_each_other ... ok
test encrypted_room_calls_are_end_to_end_encrypted ... ok
test alices_tone_reaches_carols_speakers_and_mute_stops_it ... ok
test result: ok. 9 passed; 0 failed; ... finished in 50.36s
```
All three exit 0. Multi-SFU audio across the two loopback call services works.

## Group list (`call_sticky` in the `calls` group; `--check` passes)
Status: PROVEN

```console
$ scripts/integration-groups.sh --check; echo check=$?
groups ok: 29 binaries in 5 groups
check=0
```

## Mutation check (recorded in PROGRESS.md)
Status: NOT PROVEN (not re-run; PROGRESS.md line 3608 records that without the sticky merge, `a_sticky_member_is_seen_joining_leaving_and_hidden_by_a_closed_slot` fails by timeout)

## The gate and the commit
Status: NOT PROVEN (gate not re-run here). Commit subject and trailer checked:

```console
$ git log -1 --format='%s%n%b' | sed -n '1p;$p'
feat(core): read Matrix 2.0 sticky call memberships
Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
$ git log -1 --format=%b | grep Step
Step: rtc2.3
```

## Verdict
Every outside-observable criterion was demonstrated. The mutation check and the gate were not re-run.

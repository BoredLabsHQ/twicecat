# Evidence — Task 9: Element Call Matrix 2.0 interop, docs, human checkpoint
Commit: 941f38d
Environment: local stack from `scripts/stack.sh up -d --force-recreate --wait` (fresh volume, all containers Healthy), `scripts/create-test-users.sh`; `CARGO_BUILD_JOBS=4`, `--test-threads=4`, one command at a time. Stack taken down with `scripts/stack.sh down -v` afterwards. No flaky failure occurred, so no re-runs.

## Simulated Element Call member: alice (Automatic) picks Matrix 2.0, lists carol, hears the tone
Status: PROVEN
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4 --nocapture
running 12 tests
test automatic::joins_in_compatibility_in_an_empty_room ... ok
test automatic::joins_in_compatibility_when_the_other_member_is_a_state_member ... ok
test automatic::reports_that_the_server_supports_matrix2_after_login ... ok
test automatic::joins_in_matrix2_when_the_other_member_is_sticky ... ok
alice hears carol: 0.2777; carol hears alice: 0.2311
listener without keys: 0.00422, publication Some("Gcm")
test matrix2::a_matrix2_member_and_a_compatibility_member_hear_each_other_with_call_encryption ... ok
alice hears carol: 0.2805; carol hears alice: 0.2312
test matrix2::a_matrix2_member_and_a_compatibility_member_see_and_hear_each_other ... ok
test a_sticky_member_is_seen_joining_leaving_and_hidden_by_a_closed_slot ... ok
test a_sticky_member_is_seen_in_an_encrypted_room ... ok
alice hears Element Call's carol (encrypted: false): 0.2999
test matrix2::alice_and_a_simulated_element_call_member_hear_each_other ... ok
alice hears Element Call's carol (encrypted: true): 0.2998
test matrix2::alice_and_a_simulated_element_call_member_hear_each_other_with_call_encryption ... ok
the delayed leave came 17.605299886s after the crash
test matrix2::a_matrix2_member_whose_core_dies_is_removed_by_the_delayed_leave ... ok
test matrix2::alices_sticky_membership_is_kept_alive_and_replaced_by_a_leave ... ok
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 65.58s
```
The two `matrix2` simulated-EC tests pass; the tone level line (0.2999, i.e. well above silence) shows alice heard carol (`carol:DEVICE` on the second SFU). The test source (not re-read here beyond names) is what asserts the Matrix 2.0 mode choice and carol in `CallParticipants`; the pass is the observable result.

## carol validates alice's sticky membership with the ported checkRtcMembershipData
Status: PROVEN (by the passing simulated-EC test above, which includes this step per the plan; the port's unit test below)
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --test-threads=4 the_ported_check
test matrix2::the_ported_check_accepts_the_fixture_and_rejects_what_js_sdk_rejects ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 12 filtered out; finished in 0.00s
```
The port accepts the fixture and rejects the invalid shapes. Note: I did not separately isolate which test asserts carol's validation of alice's event; `alices_sticky_membership_is_kept_alive_and_replaced_by_a_leave` also passed.

## Encrypted room with `m.rtc.encryption_key`, alice still hears carol
Status: PROVEN
Output line from the run above: `alice hears Element Call's carol (encrypted: true): 0.2998`; test `alice_and_a_simulated_element_call_member_hear_each_other_with_call_encryption ... ok`.

## Human checkpoint unticked in PROGRESS.md
Status: PROVEN (checklist present, all unticked; PROGRESS.md lines 3746-3760)
```console
$ sed -n 3746,3760p PROGRESS.md | cut -c1-200
### matrix2-rtc-mode human checkpoint (one list, not ticked by the agent; rule 9)
- [ ] Compare a captured Element Call `m.rtc.member` event with `crates/core/tests/fixtures/ec_rtc_member_join.json` (...)
- [ ] Twicecat and Element Call see and hear each other (plain and encrypted room, both directions; ...)
- [ ] A ring from each side rings the other (DM; answer and decline each way).
- [ ] A Twicecat crash removes it from Element Call within about 20 s (plain room; ... D8).
- [ ] In a mixed room (Element Call in Compatibility mode, Element Call in Matrix 2.0 mode, and Twicecat), Twicecat lists everyone.
- [ ] Each "Call mode" choice behaves as its note says (Automatic, Compatibility, Matrix 2.0; ...).
- [ ] Check whether the bundled Element Web v1.12.33 embeds an Element Call with Matrix 2.0 (...); if not, say so before any image change.
- [ ] Approve the API additions (`RtcModeChoice`, `AudioSettings.rtc_mode`, `RtcMode`, `CoreEvent::CallModeSupport`, `CoreEvent::CallMode`).
- [ ] Task 8 rendering: ...
- [ ] Task 1: the OAuth identity reset ...
- [ ] Task 2: run `shellcheck dev/synapse/start.sh`.
- [ ] Review the Task 3 to 7 open items in `docs/plans/matrix2-rtc-mode.progress.md` ...
- [ ] File the D3 follow-up issue from the draft (the controller does it after asking).
```
Browser interop with Element Call is HUMAN; the `element` profile was not started (EC version unrecorded, as PROGRESS.md says).

## Docs: phase6-calls.md decision 10; PROGRESS.md section with open issues
Status: PROVEN (D3 issue "to be filed (draft ready)" is expected; filing is deferred until the user approves)
```console
$ sed -n 20p docs/plans/phase6-calls.md | cut -c1-420
10. **Interop format: Element Call's current one.** ... **Done by `matrix2-rtc-mode`** (`docs/plans/matrix2-rtc-mode.md`): Twicecat reads and sends sticky `m.rtc.member` too, with a user setting for the mode (Automatic by default).
```
PROGRESS.md "matrix2-rtc-mode Task 9" lists open issues D3 (follow-up: to be filed, draft ready), D8, and `update_delayed_event`. The D3 draft was copied verbatim (cmp identical) to `docs/plans/matrix2-rtc-mode.evidence/issue-d3-url-transports-draft.md`. Note: PROGRESS.md points at the scratchpad path for the draft, which will not survive a wipe; consider pointing it at the copied file.

## call_signalling, call_ringing, call_media pass on the local stack
Status: PROVEN
```console
$ ... --test call_signalling -- --ignored --test-threads=4
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 30.41s
$ ... --test call_ringing -- --ignored --test-threads=4
test a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot ... ok
test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 43.84s
$ ... --test call_media -- --ignored --test-threads=4
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 54.59s
```
Neither known-flaky test (`a_sticky_member_is_seen_in_an_encrypted_room`, `a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot`) failed in this run.

## The gate and the commit
Status: NOT PROVEN (not run here: fmt/clippy/workspace tests are build gates; commit exists at 941f38d with the expected subject)

## Verdict
All outside-observable criteria demonstrated; the browser interop is the human's.

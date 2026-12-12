# Evidence — Task 7: Automatic mode, and what the app is told
Commit: a86fdcb
Environment: local stack (`scripts/stack.sh up -d --force-recreate --wait`, fresh volume, `scripts/create-test-users.sh`). CARGO_BUILD_JOBS=4, --test-threads=4, one command at a time, nothing in the background. Stack taken down with `scripts/stack.sh down -v`.

## Evidence hint / integration tests (alice with Automatic)
Status: PROVEN
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4
running 10 tests
test automatic::joins_in_compatibility_in_an_empty_room ... ok
test automatic::joins_in_compatibility_when_the_other_member_is_a_state_member ... ok
test automatic::reports_that_the_server_supports_matrix2_after_login ... ok
test automatic::joins_in_matrix2_when_the_other_member_is_sticky ... ok
(+ 6 earlier sticky tests)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 63.91s
```
Note: the first full run had 1 failure, `a_sticky_member_is_seen_in_an_encrypted_room` (a pre-existing Task 1-era test, not in `automatic`): "timed out; participants [alice], active call Some(1)". It passed when run alone, and the full run passed on re-run (above). One flake, under parallel load; worth watching (AGENTS.md rule 8: stop if flaky twice).

Each test shares `alice_joins(carol, want)` (crates/core/tests/call_sticky.rs): alice joins with `Automatic`; it asserts
- `CoreEvent::CallMode { room_id, mode == want }` arrives, then the next `CallState` is `Connected` (mode before Connected);
- Matrix2: carol sees a sticky membership from alice and no state membership; Compatibility: a state membership and no sticky one.
Cases: `joins_in_matrix2_when_the_other_member_is_sticky` (want Matrix2), `joins_in_compatibility_when_the_other_member_is_a_state_member` (Compatibility), `joins_in_compatibility_in_an_empty_room` (Compatibility); `reports_that_the_server_supports_matrix2_after_login` expects `CallModeSupport { matrix2_available: true }` after login.

## Pure choose_mode, six cases unit-tested
Status: PROVEN
```console
$ cargo test -p twicecat-core --lib -- --test-threads=4 choose_mode_follows_the_rule
test call::membership::tests::choose_mode_follows_the_rule ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```
`choose_mode` is at crates/core/src/call/membership.rs:458; the test is at line 1158. The test body is a table (membership.rs:1158-1190) covering Compatibility, Matrix2 with and without support, and Automatic with an empty call, all sticky, mixed, all state, and no support: all six cases.

## Join: chosen once, logged at info without IDs
Status: PROVEN (code inspection, plus the integration runs)
```console
$ sed -n 316,320p crates/core/src/call/mod.rs
        let mode = membership::choose_mode(rtc_mode, sticky_supported, &others);
        if rtc_mode == RtcModeChoice::Matrix2 && mode == RtcMode::Compatibility {
            tracing::warn!("Matrix 2.0 calls need sticky events; joining in compatibility mode");
        }
        tracing::info!(?rtc_mode, ?mode, "chose the MatrixRTC mode for this call");
```
The info line carries only the two mode enums, no room, user or delay IDs. "Chosen before the delayed leave" and "kept for rejoins" were not separately exercised; the sticky integration tests (including the delayed-leave test) pass with the chosen format.

## CallModeSupport: false on failure, retried at next join
Status: PROVEN (unit)
```console
$ cargo test -p twicecat-core --lib -- --test-threads=4 mode_support_reports_false_for_a_failed_check_and_retries_it
test engine::tests::mode_support_reports_false_for_a_failed_check_and_retries_it ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```
After login, `CallModeSupport { matrix2_available: true }` is shown by the integration test above.

## CallMode before CallState::Connected
Status: PROVEN (asserted in `alice_joins`, passing in all three join tests, see above)

## scripts/check-core-api.sh passes
Status: PROVEN
```console
$ scripts/check-core-api.sh; echo exit=$?
exit=0
```
(no output on success)

## The gate
Status: NOT PROVEN (not run by me; fmt/clippy/workspace tests are outside this evidence run)

## Commit
Status: PROVEN
```console
$ git log -1 --format=%s%n%b a86fdcb | grep -E "^feat|^Step"
feat(core): choose the MatrixRTC mode automatically and report it
Step: rtc2.7
```

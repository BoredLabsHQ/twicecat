Task 1: done (commit `fix(app): close a room's notifications once it is read`, Step: issue-93.1)

Task 1 mutations (each reverted; `cargo test -p twicecat-app --lib notification_flow`):
- removed the `read_receipt` hook: `reading_the_room_here_closes_its_notification_and_forgets_the_fold` fails;
- dismissed on any count of 0 / any present room (not only a drop from >0): `counts_that_do_not_drop_to_zero_close_nothing` fails (with `reading_elsewhere...`, `a_room_hidden_by_a_filter...` and `another_rooms_receipt...`);
- treated a room missing after the diffs as read: `a_room_hidden_by_a_filter_is_not_read` fails;
- left out `Folding::forget`'s removal: the `replace: None` assertion of the read-here test fails.

Task 1: complete (6dae489..eeff770, gate ok, review PASS)
  notes: non-blocking: logout test final len()==2 assertion is indirect; cargo deny and flatpak.sh check not run (no lock change in Task 1)

Task 2: done (commit `fix(deps): bump windows to 0.101.0`, Step: issue-93.2)

Task 2 mutation (reverted): removing `Win32_System_Variant` from crates/audio's `windows` features makes
`cargo clippy -p twicecat-audio --target x86_64-pc-windows-gnu --all-targets -- -D warnings` fail with
`error[E0599]: no method named Activate found for struct windows::Win32::Media::Audio::IMMDevice` at `crates/audio/src/wasapi/stream.rs:200`.
With the feature restored, the same command with `--locked` passes.

Lock structural compare (`git show main:Cargo.lock` vs the new lock, package set plus each package's resolved dependencies):
- removed: none; no version changed.
- added: the 13 `windows*` 0.101.0 packages (windows, -collections, -core, -future, -implement, -interface, -link, -numerics, -reference, -result, -strings, -threading, -time).
- re-pointed edges: twicecat-app and twicecat-audio to windows (and windows-core) 0.101.0; windows-sys 0.59.0 -> 0.61.2 in arboard, dirs-sys, errno, nu-ansi-term, quinn-udp, rustix, rustls-platform-verifier, tempfile; windows-sys 0.48.0 -> 0.61.2 in winapi-util; getrandom 0.3.4 -> 0.4.3 in tempfile. These are the nine of the plan (the nine re-pointed crates: arboard, dirs-sys, errno, nu-ansi-term, quinn-udp, rustix, rustls-platform-verifier, tempfile, winapi-util).
- the remaining differences are text only: `windows-link` (and windows-collections/-future/-numerics/-threading inside `windows 0.62.2`) now carry a version suffix in the lock because two versions exist; the same package is resolved.

`cargo tree --target x86_64-pc-windows-gnu -i windows@0.62.2 -e normal --locked`: dependents are cpal 0.18.2, gilrs-core 0.6.8, tauri-winrt-notification 0.8.1 only.
`cargo tree --target x86_64-pc-windows-gnu -i windows@0.101.0 -e normal --locked`: dependents are twicecat-app and twicecat-audio only.

`cargo deny --workspace check` (0.20.2, via scripts/fetch-cargo-deny.sh): exit 0, `advisories ok, bans ok, licenses ok, sources ok`; 76 duplicate-version warnings (71 before); deny.toml unchanged.
`scripts/flatpak.sh sources` then `check`: ok.
Windows gate (workspace clippy and unit tests on Windows): not run here; for the user or the CI Windows leg.

Task 2: complete (2182a8a..92d1291, gate ok, review PASS after 1 fix round)
  notes: Windows gate (clippy + unit tests on Windows) pending: user or CI Windows leg; first review FAIL was a missing PROGRESS.md citation, fixed and folded

Task 3: done (commit `fix(app): show and close Windows notifications through WinRT`, Step: issue-93.3)

Task 3 mutation (reverted): `toast_xml` without `escape_markup` on the title (`xml_safe(title)` only): `toast_xml_escapes_the_title_and_not_the_body_twice` and `toast_xml_cannot_gain_an_element` fail on Linux; restored, all `notifications` tests pass.
The `toast_xml` and `next_toast_id` stubs were first written returning empty/0: the 5 new tests failed, then passed with the implementation.
Windows gate (workspace clippy and unit tests, including `windows_accepts_the_toast_documents`): not run here; for the user or the CI Windows leg.

Task 3: complete (de729eb..063e232, gate ok, review PASS)
  notes: Windows gate (clippy + unit tests incl. cfg(windows) test on Windows) pending: user or CI Windows leg; reviewer compiled the cfg(windows) code in a scratch crate for x86_64-pc-windows-gnu (clippy -D warnings ok). Suggestions: NEXT_ID restarts at 1 each launch so an old toast with the same tag may be replaced (harmless); commit trailer reworded (Fixes: #93). Task 1/2/3 SHAs rewritten by filter-branch: f94572d, dd31e4c, 063e232.

Final review: VERDICT: FAIL (1 critical: scripts/check-commits.sh main rejects the plan and ledger commits; warnings: late NotificationShown after logout, filtered-room read not dismissed, Q3 answer not recorded in plan, stale PROGRESS.md line)

Task 3 gate (at 063e232, before the final-review fixes): `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `scripts/check-app-deps.sh`, `scripts/check-core-api.sh`: all ok (exit 0). `Cargo.lock` unchanged by Task 3.

Final-review fixes (A-F): A late `NotificationShown` with no logged-in user is dismissed at once and `LoggedIn` dismisses the tracker (test first: `logging_out_closes_every_notification`, `a_notification_shown_between_logout_and_login_is_closed_at_login` fail without the fix); B known limits documented (rustdoc, plan, PROGRESS.md, checkpoint); C Q3 answer (yes) recorded in the plan and PROGRESS.md; D stale 93.1 limit marked fixed by 93.3; E `_wait` comment and plan wording; F branch rewritten to the plan commit `docs(plan)` plus one commit per step, no `ledger:` commits (`scripts/check-commits.sh main` passes). Gate after the fixes: fmt, clippy, test, check-app-deps, check-core-api, cargo deny, flatpak.sh check: see the final report.

Final review: VERDICT: PASS (re-review of 3ff825f..ba522bd after fixes; Linux gate ok; Windows gate pending user/CI)

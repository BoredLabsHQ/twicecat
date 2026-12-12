# Evidence — Task 8: "Call mode" page in the call settings (app)
Commit: 3b0a6df
Environment: no stack, no GUI. `CARGO_BUILD_JOBS=4 cargo test -p twicecat-app -- --test-threads=4`, then the ignored gallery writer with `TWICECAT_GALLERY_DIR=target/ui-gallery-ev TWICECAT_GALLERY_ONLY=audio-call-mode` (the writer renders offscreen; `target/` is git-ignored, the directory was removed afterwards). Output trimmed to the relevant lines.

## The page: AudioPage::CallMode, order, sends()
Status: PROVEN (unit)
```console
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-app -- --test-threads=4
test audio_settings::tests::pages::the_call_mode_page_sits_between_announce_and_diagnostics ... ok
test audio_settings::tests::pages::every_page_builds_in_every_state ... ok
test audio_settings::tests::pages::every_message_belongs_to_a_page_and_the_pages_cover_them_all ... (in the passing 1352)
test result: ok. 1352 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.56s
```
The first test asserts ALL.len()==10, label "Call mode", index right after Announce and right before Diagnostics, `sends() == ["RtcMode"]`. `every_message_belongs_to_a_page_and_the_pages_cover_them_all` uses `sample_messages()`, which now contains `RtcMode` (diff), covering the consistency criterion. (The consistency test's own line was not in my grep filter; the suite total shows 0 failures.)

## Three choices, notes, "Matrix 2.0" gating, stored Matrix2 stays shown
Status: PROVEN (unit) for the gate; wording seen in the gallery images (supporting)
```console
test audio_settings::tests::pages::matrix2_can_be_chosen_only_while_the_server_supports_it ... ok
test audio_settings::tests::pages::a_stored_matrix2_stays_shown_without_server_support ... ok
```
The first sends nothing for `RtcMode(Matrix2)` before any `CallModeSupport`, sends it after `matrix2_available: true`, and closes again on a later `false`; Compatibility works either way. The second keeps stored Matrix2 selected without support and builds the view. The labels and notes are visible in the images below.

## "This call uses: ..." / "Applies to the next call"
Status: PROVEN (unit)
```console
test audio_settings::tests::pages::the_call_mode_line_follows_the_call ... ok
test audio_settings::tests::pages::the_call_mode_is_kept_for_a_rejoin_of_the_same_room ... ok
test audio_settings::tests::pages::the_call_mode_ends_with_a_switch_to_another_room ... ok
```
`the_call_mode_line_follows_the_call` checks "Applies to the next call" -> "This call uses: Matrix 2.0" -> (CallState Left) "Applies to the next call" -> "This call uses: Compatibility" -> (Idle) "Applies to the next call".

## Saving: only rtc_mode changes, through UpdateAudioSettings
Status: PROVEN (unit)
```console
test audio_settings::tests::pages::choosing_a_call_mode_sends_only_that_field ... ok
test audio_settings::tests::pages::the_current_choice_sends_nothing ... ok
```
The first sets rtc_mode back to the stored one on the sent settings and asserts equality with the stored settings (nothing else changed). The code path is `edit_audio` (diff), so the UI follows the echoed `AudioSettings`.

## App unit tests listed in the plan
Status: PROVEN
All of the tests above pass: command with other fields untouched, availability gate, line and `Left` clearing, `ALL`/`index()`, page-message consistency.

## Gallery: shot audio-call-mode is added and built
Status: PROVEN
```console
test the_fixture_reaches_every_screen_it_names ... ok
test result: ok. 135 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 51.00s   (tests/ui_gallery.rs)
$ TWICECAT_GALLERY_DIR=target/ui-gallery-ev TWICECAT_GALLERY_ONLY=audio-call-mode CARGO_BUILD_JOBS=4 cargo test -p twicecat-app --test ui_gallery -- --ignored --test-threads=4
test write_the_gallery ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 135 filtered out; finished in 2.16s
$ ls -l target/ui-gallery-ev   (32 PNGs: 2 shots x 4 palettes x light/dark x comfortable/compact; sizes 210467..223425 bytes)
-rw-rw-r-- 210467 audio-call-mode-twicecat-dark-comfortable.png
-rw-rw-r-- 216941 audio-call-mode-twicecat-light-comfortable.png
-rw-rw-r-- 221124 audio-call-mode-unavailable-twicecat-light-comfortable.png
```
Images land in `target/ui-gallery-ev/` (the test resolves `TWICECAT_GALLERY_DIR` from the workspace root; default `target/ui-gallery`). Two are kept, 217 KB and 221 KB:
- `docs/plans/matrix2-rtc-mode.evidence/task-8-audio-call-mode.png` (twicecat light comfortable)
- `docs/plans/matrix2-rtc-mode.evidence/task-8-audio-call-mode-unavailable.png` (same variant)

What I saw (supporting only; how it looks stays HUMAN): the Voice & audio card with "Call mode" highlighted between "Announce" and "Diagnostics". Heading "Call mode" and an intro line. Three radios: "Automatic (recommended)" (selected in the first image) with "Twicecat picks for each call: Matrix 2.0 when everyone already in the call uses it, Compatibility otherwise."; "Compatibility" with "Works with every Element Call."; "Matrix 2.0" with "Needs Element Call 0.30 or later and a homeserver with sticky events." First image ends with "This call uses: Matrix 2.0". In the second image "Matrix 2.0" is faded and shown selected, with the extra note "Your homeserver does not support it", and the last line reads "Applies to the next call".

## scripts/check-app-deps.sh passes
Status: PROVEN
```console
$ scripts/check-app-deps.sh; echo exit=$?
exit=0
```
(no output on success)

## Human checkpoint in PROGRESS.md, unticked
Status: PROVEN (present, unticked; not for the agent to tick)
```console
- [ ] Human: the "Call mode" page renders in light and dark themes (`audio-call-mode`, `audio-call-mode-unavailable` in the gallery).
- [ ] Human: the disabled "Matrix 2.0" and its note read well (faded radio, "Your homeserver does not support it"; a stored Matrix 2.0 stays selected).
- [ ] Human: the call bar's settings button reaches the page during a call (Voice & audio card, then "Call mode").
- [ ] Human: the "This call uses" line is right in a Matrix 2.0 call and in a Compatibility call.
- [ ] Human: the choice survives a restart.
```

## The gate and the commit
Status: NOT PROVEN (gate: only the app tests and check-app-deps were run here, per the load limit; fmt/clippy/workspace tests not rerun). Commit subject `feat(app): choose the MatrixRTC mode in the call settings` is the HEAD log entry; the `Step: rtc2.8` trailer was not inspected.

## Verdict
All outside-observable criteria exercised passed. Rendering remains HUMAN.

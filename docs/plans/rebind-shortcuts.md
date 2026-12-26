# Rebindable Keyboard Shortcuts Plan
Status: APPROVED (human, 2026-12-18: Q1 out of scope, Q2 one binding plus Clear, Q3 Keyboard page)

## Goal
Fix GitHub issue #96: let users change the app's keyboard shortcuts from **Settings → Keyboard**. Each app-owned chord gets **Change…** and **Reset**, and the page gets **Reset all**. Custom bindings are saved on this device. One source, the defaults plus the user's overrides, keeps driving both the key handling and the Settings list, so they cannot drift apart.

The work goes on the branch `feat/rebind-shortcuts`, with one commit per task: type `feat`, scope `app` (Task 2 also touches `core`), trailer `Step: keys.N`. Each commit updates `PROGRESS.md` (sections "Rebindable shortcuts steps" and "Rebindable shortcuts human checkpoint") and the ledger `docs/plans/rebind-shortcuts.progress.md`.

## What exists today (surveyed at `010fcd4`)
- **One table.** `SHORTCUTS` in `crates/app/src/keys.rs` is a `const` list of `Binding { keys: &'static str, action, bound: Option<(Trigger, Shortcut)> }`. `Trigger { key: KeySpec, command, shift, alt }` uses an abstract `command` (Ctrl, or Cmd on macOS), and `matches()` resolves it through `Platform`. `widget(..)` rows (Enter, Shift+Enter) are listed but never matched.
- **Who matches keys:**
  - `keys::event_message`, the window listener. It runs inside `iced::event::listen_with` in `state.rs:3431`, which takes a non-capturing closure, so it cannot read `App` state today.
  - `composer::shortcut` (`composer.rs:135`), inside the editor's `key_binding` closure. That closure may capture: `iced_widget-0.14.2/src/text_editor.rs:313` takes `impl Fn(KeyPress) -> Option<Binding<Message>> + 'a`.
  - Tests in `calls.rs:2918-2972` call `shortcut_for` directly.
- **Rebindable rows.** The 17 shortcuts that `composer_takes` lists are exactly the chords the issue calls app-owned: Ctrl+K, Ctrl+B, Alt+Up/Down, Ctrl+Shift+Up/Down, Ctrl+U, Ctrl+,, Ctrl+Shift+M/D/O/E/A/X, and Ctrl+= / Ctrl+- / Ctrl+0. Tab, Shift+Tab, Esc and the switcher's Up/Down are `bound` too, but widgets or the system own them, so they stay fixed.
- **Settings list.** `screens/settings.rs::keyboard_page` prints `SHORTCUTS` rows, with the note "On macOS, Ctrl is Cmd."
- **Docs.** `docs/accessibility.md` has the keyboard map. The tests `accessibility_doc_lists_every_shortcut` and `the_accessibility_check_notices_a_removed_row` keep it in step with the table's default labels.
- **A key-capture flow already exists** for push-to-talk:
  - `audio_settings.rs`: `AudioMessage::CaptureKey` / `CancelCapture` / `Captured`, `audio_ui.capturing`, `capture()` returning `Capture::{Wait, Cancel, Refused, Bound}`, and `capture_message`, the subscription used while capturing;
  - `keys.rs:553`: no shortcut acts while `audio_ui.capturing` is set.
- **Storage.** `UiSettings` (`crates/core/src/api/rooms.rs:557`) is `Copy`. `crates/core/src/paths.rs` parses `settings.json` field by field (`settings_from_map`: a bad field takes its default) and writes it by hand (`write_settings`, about line 490; the serializer guard forbids serde derives there). The file is capped at 64 KiB.
  - I tried dropping `Copy` from `UiSettings`: only 7 call sites break (`state.rs:855`, `settings.rs:398,1337`, `sections.rs:1303`, `paths.rs:1319` and two tests). All are fixed with `.clone()`.

## Decisions (proposed)
1. **What can be rebound.** Only the 17 chord rows. A new `Shortcut::rebindable()` returns true for exactly those, and a test checks it equals `composer_takes`. Tab, Shift+Tab, Esc, the switcher arrows, Enter and Shift+Enter keep their keys and show greyed out, without buttons.
2. **A chord** is `Chord { key: KeySpec, ctrl, alt, shift, logo }`, with the real modifiers (the issue's "custom bindings store the actual modifiers"). A default row's abstract `command` becomes `ctrl` or `logo` through `Platform`, so matching is one exact comparison of all four modifiers plus the key. This is the same rule `matches()` applies today, so the defaults behave as before (a table test covers both platforms).
3. **Keys a custom chord may not use (reserved):**
   - Enter, Tab and Esc, with any modifiers.
   - Up/Down with no modifier, or with Shift only.
   - Command+C/V/X/A/Z/Y and Command+Shift+Z (copy, paste, cut, select all, undo, redo), where Command means Ctrl, or Cmd on macOS.
   - The keys the composer's editor gives a meaning of its own (iced 0.14.2 `text_editor::Binding::from_key_press`), because the composer matches shortcuts first: Backspace and Delete with any modifiers; Left/Right/Home/End with the jump modifier (Ctrl; Alt on macOS), with or without Shift; on macOS Cmd+Left/Right (with or without Shift) and Ctrl+A/E/B/F/H/D alone. Up/Down with Ctrl or Alt move as the plain arrows do and stay free (review of PR #107).
   - A lone modifier key. Capture keeps waiting, like push-to-talk's `Capture::Wait`.
   - A chord with no Ctrl, Alt or Cmd/Super. Exception: F1–F24, alone or with Shift. A bare letter must never fire while typing in the composer.

   A refused chord shows a one-line reason, and capture keeps waiting.
4. **Conflicts.** If the chord is already on another shortcut, capture stops and the row shows "Ctrl+K is already used for *Switch room*" with **Swap** and **Cancel**. Swap gives the other shortcut this row's old chord. Two actions never end up on one chord: every change goes through `Keymap::set`, which refuses a taken chord, and a test checks that no two effective rows ever share a chord.
5. **Saving.** `settings.json` gets `"shortcuts": { "<action id>": "<chord>" }`, for changed rows only, so later default changes still reach rows the user hasn't touched.
   - Action ids are stable snake_case names, for example `switcher` and `toggle_mute`. A test pins every id, because renaming one would silently drop saved bindings.
   - The chord text uses fixed English names: `Ctrl`, `Alt`, `Shift`, `Super`, then the key, for example `Ctrl+Shift+M`, `Alt+ArrowDown` or `Super+K`. The same text in the file means the same chord on every OS.
   - `core` only stores the strings. It keeps at most 64 entries and caps ids and chords at 64 ASCII characters each. `app` parses them.
   - When loading, an unknown id, an unparsable or reserved chord, or a conflict drops that override, and the row falls back to its default. Conflicts are resolved by dropping overrides in table order until none is left. The defaults never conflict (`keys_are_listed_once`), so this always ends.
   - If anything was dropped, Settings → Keyboard shows one notice: "Some saved shortcuts could not be used and were reset."
6. **Labels.** Settings shows each row's effective chord. On macOS `logo` reads "Cmd" and `ctrl` reads "Ctrl". Elsewhere they read "Super" and "Ctrl". The page note becomes "On macOS, Ctrl is Cmd for the default shortcuts." The static `keys` labels stay as the defaults that `docs/accessibility.md` documents. A test checks that every default chord's generated non-macOS label equals its static `keys` text.
7. **How the listener reads the keymap.** The window listener gets the keymap through `Subscription::with(keymap)` (`iced_futures-0.14.0/src/subscription.rs:226`), so the closure stays non-capturing. The composer's `key_binding` closure captures an `Rc`/clone of it. `Keymap` derives `Hash`, as `with` needs. I will check this against the pinned source before Task 3 (AGENTS.md rule 2). If it does not fit, the fallback is a raw key message that `App::update` resolves.

## Open questions for the human
- **Q1. Global call shortcuts** (mute, deafen and the others while Twicecat is in the background): **proposed out of scope** for this plan. It needs `twicecat-ptt`'s global key sources and the per-OS checks. I can open a follow-up issue for it.
- **Q2. More than one binding per action, or none:**
  - **Proposed:** one binding per action, plus a **Clear** button that unbinds a row. Push-to-talk already has Clear, and some users need to free a chord for an input method or a screen reader. A cleared row is stored as `"<id>": ""`.
  - Instead: Change and Reset only, as the issue says.
- **Q3. Placement:** rows stay on the existing **Keyboard** page, for everyone and not only under Advanced. Your settings rule exposes everything the API allows, and this is a basic setting.

## Tasks
1. **Keymap model** (`crates/app/src/keymap.rs`, new; `keys.rs` delegates to it). Pure code, no UI, no storage:
   - `Chord` with `parse`, `to_string` and `label(platform)`;
   - `Shortcut::id` / `from_id` and `rebindable`;
   - `Keymap { overrides }` with `effective`, `shortcut_for`, `set` (which returns `Taken(other)`, `Reserved` or `NeedsModifier`), `swap`, `clear`, `reset`, `reset_all` and `from_saved(pairs) -> (Keymap, dropped)`;
   - `keys::shortcut_for` keeps its signature and uses `Keymap::default()`, so behaviour is unchanged.

   Tests: round trips, every reserved chord, a conflict, a swap, load fallbacks, defaults identical to today's on both platforms, ids pinned, and labels equal to `SHORTCUTS.keys`.
2. **Storage** (`crates/core`: `UiSettings` drops `Copy` and gains `shortcuts: Vec<(String, String)>`; `paths.rs` reads and writes it with the caps; the 7 call sites get `.clone()`). The app builds its `Keymap` from `ui_settings.shortcuts` at load and after each save. Tests: a round trip, an oversized or malformed `shortcuts` value takes the default without touching other fields, and the existing tests still pass.
3. **Matching from the effective keymap.** The window listener and the composer's binding use `App`'s keymap, and the `calls.rs` tests use `Keymap::default()`. Tests: a rebound Ctrl+K opens the switcher on the new chord, the old chord does nothing, and the composer takes the new chord and not the old one.
4. **Settings UI.**
   - The Keyboard page shows effective labels, with **Change…**, **Reset** (and **Clear**, if Q2 is yes) per rebindable row, **Reset all**, and greyed fixed rows.
   - Capture reuses the push-to-talk pattern. While capturing, no shortcut acts, and Esc cancels.
   - The conflict prompt offers Swap and Cancel, plus the refused-chord line and the dropped-on-load notice.
   - `docs/accessibility.md` says how to change shortcuts.

   Tests: handler tests for every message, the page lists effective chords, and capture plus swap through `App::update`.

## Rules for every task (AGENTS.md)
- **Rule 2:** every iced API is cited file:line from `~/.cargo/registry/src/*` in the ledger.
- **Rule 3:** no version, crate or feature changes.
- **Rule 4:** `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass, and so does `scripts/check-app-deps.sh`.
- **Rule 6:** nothing logs key presses.
- **Rule 7:** `crates/app` reaches the stored strings only through `twicecat_core::api::UiSettings`.
- **Rule 9, the human checkpoint:**
  - rebind Ctrl+K on Linux (X11 and Wayland), Windows and macOS, restart, and check the new chord works and the old one does nothing;
  - a macOS Cmd binding and a Ctrl binding behave differently;
  - Swap, Reset and Reset all in a real window;
  - the capture prompt with an IME or a non-Latin layout.

Plan: docs/plans/rebind-shortcuts.md (issue #96); branch feat/rebind-shortcuts

Plan: approved by the human 2026-12-18 (Q1 global call shortcuts out of scope; Q2 one binding per action plus a Clear button; Q3 rows on the Keyboard page)
Task 1: implemented (keys.1), awaiting human review
  files: crates/app/src/keymap.rs (new), crates/app/src/keys.rs, crates/app/src/lib.rs, PROGRESS.md
  notes: Chord holds the real modifiers (ctrl, alt, shift, logo); a default Trigger's `command` maps to ctrl (Other) or logo (Mac) in Chord::from_trigger, and matching is an exact compare of all four, the same rule the removed keys::matches applied, so keys::shortcut_for (now Keymap::new(platform).shortcut_for) behaves as before: every existing keys.rs, calls.rs and composer test passes unchanged. Keymap keeps only changed rows (None = cleared, per Q2); set refuses a taken chord (Taken), swap gives the other row the old chord (or none), reset = set(default) so a held default asks for a swap, from_saved drops unknown/fixed/repeated ids and unreadable or refused chords, then drops overrides (last in table order) until no chord is shared, counting each drop.
  deviation: Chord::from_press returns Option<Result<Chord, Refusal>> instead of Option<Chord>: None is a lone modifier (keep waiting), Err(Unsupported) a key a chord cannot name, so Task 4 can tell "wait" from "refused". Refusal::Unsupported is also returned by refusal() for a hand-built chord with a key outside the table.
  macOS note: a captured chord stores iced's modified_key, so Alt+K on macOS (which types a symbol) is stored as Alt+<symbol>; it still matches the same press. Human checkpoint for Task 4.
  tests (22, keymap::tests): rebindable == composer_takes; ids pinned; default labels equal SHORTCUTS.keys on Other; Ctrl vs Cmd defaults; every rebindable default passes the rules on both platforms; saved text round trips (incl. "Ctrl++", named keys, non-ASCII) and bad text refused; labels (Cmd/Super, Esc, Left, ß); every reserved chord; needs-modifier and function keys; from_press (modifiers wait, media key and Unidentified unsupported); set/swap/clear/reset/reset_all; saved/from_saved round trip and fallbacks; collision chain (3 drops); a 2000-step pseudo-random walk per platform keeps every chord unique and reloads identically from saved().
  grep: no tracing/log/println/dbg in keymap.rs.
  pinned API cites (iced_core-0.14.0 in ~/.cargo/registry/src/*):
    - keyboard::Key::{Named, Character, Unidentified}: src/keyboard/key.rs:12,17,20; Key::as_ref: key.rs:26
    - keyboard::key::Named (derives Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash): key.rs:131; variants used incl. Super :180, MediaPlayPause :394, F24 :812
    - Modifiers::{SHIFT, CTRL, ALT, LOGO}: src/keyboard/modifiers.rs:8,13,18,24; shift(), control(), alt(), logo(): modifiers.rs:48,55,62,69
  review follow-up (PR #107): Chord::is_editor_key reserves what the composer's editor binds itself (it runs after the composer's shortcut match, so a custom chord there took the edit away): Backspace/Delete with any modifiers; Left/Right/Home/End with Modifiers::jump (Ctrl; Alt on macOS), Shift or not (Motion::widen: WordLeft/Right, DocumentStart/End); macOS Cmd+Left/Right (macos_command: Home/End) and Ctrl+A/E/B/F/H/D alone (convert_macos_shortcut). Up/Down widen to themselves and stay free (NextUnread/PreviousRoom defaults). Plain Delete is now Reserved rather than NeedsModifier. Test: keymap::tests::the_composers_editing_keys_are_refused (both platforms, and the near misses that stay free).
    - iced_widget-0.14.2/src/text_editor.rs: Binding::from_key_press :1177-1254, motion() :1393, convert_macos_shortcut :1507 (modifiers == CTRL only)
    - iced_core-0.14.0/src/keyboard/modifiers.rs: jump() :94 (Alt on macOS, else Ctrl), macos_command() :106; src/text/editor.rs Motion::widen :151
Task 2: not started
Task 3: not started
Task 4: not started

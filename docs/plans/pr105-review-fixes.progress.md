Task 1: done (history rebuilt with `git rebase -i` `edit` on sel.1 and sel.2 instead of `--fixup` + autosquash: the sel.1 tests use no `Rig`, which only exists from sel.2, so one fixup on top of sel.2 could not replay onto sel.1 without conflicts; the result is the same five commits).

iced citations (rule 2), all in `~/.cargo/registry/src/*/`:
- `iced_core-0.14.0/src/text.rs:379-402`: `Span` fields are public (used by `unlink`, links do not affect layout).
- `iced_core-0.14.0/src/text/paragraph.rs:67`: `Paragraph::span_bounds(index)`.
- `iced_core-0.14.0/src/shell.rs:41`: `Shell::publish`.
- Message order for one event: `iced_winit-0.14.1/src/lib.rs:1154-1166` runs `UserInterface::update`, which collects the widget's published messages into `messages`; only afterwards (`:1189-1197`) are the events broadcast to subscriptions, where the window event listener makes `Message::Shortcut`. So `EscapeSpent` is handled before the shortcut of the same key press (the composer's `escape_spent` relies on this too).

Findings:
- `7d1f4bf` did not pass `clippy -D warnings` on its own (unused `use crate::theme;`, used only from sel.2 on); the import moved to sel.2.

Checks (all pass): `cargo fmt --all --check`; `git rebase --exec 'cargo clippy --workspace --all-targets -- -D warnings' 8df32f4` on every commit; `cargo test --workspace` (tip); `scripts/check-app-deps.sh`; no `tracing::`/`log::`/`println!`/`eprintln!` in `ui/selectable.rs`.
Left for the human: CPU measurement of Advanced shaping, highlight look, Esc with a dialog, the switcher and the room panel (PROGRESS.md checkpoint).

Task 1: complete (8df32f4..f9f8d9d, gate ok, review PASS)
  notes: none blocking. Reviewer did not verify the iced citations, per-hunk PROGRESS placement, or sel.2 clippy on its own (the implementer's rebase --exec covered it).
Final review: VERDICT: PASS
  notes: W1 composer Esc binding (state.rs:2644 'self.escape_spent = self.composer_has_escape_work()') can overwrite EscapeSpent in the same key press when the composer is focused with a selection present; fix = '||' and skip composer.escape() when set, plus App test. W2 ledger: commits (6e7cd79, 8966d01) are not an allowed type on a branch and lack Step trailers: fold into f9f8d9d or reword as docs(plan) before force-push; PR body still lists the Esc limitation and plan/ledger note. Suggestions: repeat Esc publishes EscapeSpent (keys.rs:467 drops repeats); rail_escape and sidebar_menu_shortcut ignore the flag; drop the unrelated children().is_empty() assertion in the drag test; add click-on-large-block cost to CPU checkpoint.

Follow-up (user asked for Final-review warning 1 to be fixed): composer_key_at returns early on ComposerKey::Escape when escape_spent is set; folded into the sel.2 commit. Gate ok (fmt, clippy per commit, test --workspace, check-app-deps), review PASS.
  notes: W1 thread panel: its timeline comes after the main composer in tree order, so with the thread panel selection, a focused composer and a pending reply, ComposerKey::Escape arrives before EscapeSpent and the reply is cancelled (narrow: needs Tab back into the composer; no layer closes wrongly). W2 stale flag: EscapeSpent is also published for Ctrl+Esc and repeat Esc, which produce no Shortcut, so the next plain Esc is swallowed once (lost keystroke only). Fix ideas: publish only for an unmodified non-repeat Esc; defer the reply cancel to the Shortcut step. Left as known limits.

W2 (stale flag) fixed after the rebase on main, folded into the sel.2 commit: the widget and its menu use only a plain Esc that is not an auto-repeat (`is_escape_key`), the same Esc `keys.rs` acts on; any other Esc is left alone. Test: `an_esc_that_no_shortcut_follows_is_not_used`. W1 (thread panel) stays a known limit.

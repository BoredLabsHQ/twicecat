# PR #105 Review Fixes Plan
Status: APPROVED

## Goal
Address the review on PR #105 (`feat/message-text-select`, the selectable message text from `docs/plans/message-text-select.md`):
1. **Drag cost.** A drag over a long block must not lay out a paragraph for every selected line on each `CursorMoved`.
2. **Esc.** An Esc that clears a selection or closes the text menu must not also close a dialog, panel or the switcher.
3. **Shaping.** Plain bodies now always use Advanced shaping. The human checkpoint must ask for a CPU measurement of this, not only a look.
4. **`sync`.** A comment must explain that the selection follows the tree position.
5. **Memory.** `State::clear` must drop `model` and `shadow` when no menu is open, so pressed blocks do not keep shadow paragraphs forever.

It also fixes the two `PROGRESS.md` nits from the review.

All of this fixes code that the branch itself adds and is not on `main` yet. Under AGENTS.md rule 5, each change is folded into the commit that added the code with `git commit --fixup=<sha>` and `git rebase --autosquash`. The branch still reads as five commits: `de5ae42` (plan), `7d1f4bf` (sel.1), `5412e69` (ledger), `79e7087` (sel.2) and `2e206d7` (ledger). The rebase base is the merge-base with `main`, `8df32f4`. This plan does **not** rebase onto the newer `main`.

The fixes go into two commits:
- **Into `7d1f4bf` (sel.1):** points 1, 4 and `State::clear` from point 5, the shaping checkpoint item, and the highlight nit.
- **Into `79e7087` (sel.2):** all of point 2 (Esc), plus `MenuOverlay::close` dropping the shadow. Point 2 goes here because the `PROGRESS.md` Esc lines (sel.1 checkpoint line "only one selection at a time… Esc" and the sel.2 Esc item) were last changed by `79e7087` (`git blame`). A fixup into `7d1f4bf` that touched them would conflict when sel.2 is replayed. `79e7087`'s message body gains a sentence about Esc, through `git commit --fixup=amend:79e7087`.

`git stash@{0}` holds an earlier partial attempt. It may be read as a hint, but this plan does not depend on it. Its whole-line path is equivalent to the one below, but it still calls `split_lines` for the edge lines on every event.

### Facts checked at `2e206d7`
- **`ui/selectable.rs::quads_for` (line 531)** calls `split_lines(&self.spans)` (clones every span) and runs `Paragraph::with_spans` for **every** line the range touches, on each `CursorMoved` while dragging (line 756 → `refresh_quads`).
- **`build_shadow` (line 476)** already computes the per-line spans once. It keeps only the paragraph and drops the spans.
- **`State::clear` (line 436)** keeps `model` and `shadow`. `ensure_shadow` (line 563) rebuilds both lazily, so dropping them is safe.
- **Who captures Esc today:**
  - the widget (line 788), only while `state.range().is_some()`;
  - `MenuOverlay::update` (around line 1027), while the menu is open.
  
  Neither publishes a message.
- **How the composer's Esc is spent:**
  - `state.rs:2636` sets `self.escape_spent = self.composer_has_escape_work()` from the composer's key binding message;
  - `keys.rs:551` takes it in `on_shortcut`;
  - `keys.rs:559` returns early for `Shortcut::Escape` with `captured == true`.
  
  `Message` is `#[derive(Debug, Clone)]` (`state.rs:205`).
- **Call sites of `selectable_rich`:** `rich_text.rs:434` (`paragraph`), `:458` (`plain_view`) and `:557` (`code_block`), plus the tests in `selectable.rs` (line 1309).
- **Shaping:** `iced_widget-0.14.2/src/text/rich.rs` has no `shaping` setter, and `rich_text` is always Advanced. So plain bodies cannot go back to `Shaping::Auto` without leaving `rich_text`. This plan only measures the cost; it does not change it.
- **`docs/accessibility.md:46`** documents the Esc order one layer per press.

### Rules (AGENTS.md)
- **Rule 2:** every iced API used is already cited in `docs/plans/message-text-select.progress.md`, or is checked in `~/.cargo/registry/src/*/iced_*-0.14.*` and cited file:line in the ledger `docs/plans/pr105-review-fixes.progress.md`. The ledger also cites the `iced_winit`/`iced_runtime` 0.14 lines showing that messages a widget publishes for an event are handled before the window event listener's message for that event. The composer's `escape_spent` already depends on this order.
- **Rule 3:** no version, crate or feature change.
- **Rules 4 and 7:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` and `scripts/check-app-deps.sh` pass.
- **Rule 5:** branch-only `--fixup` commits, then autosquash. Do not push: the force-push (`--force-with-lease`, feature branch only) is left to the human/controller.
- **Rule 6:** no logging of span or selection text.
- **Rule 9:** the CPU measurement, the highlight look and the Esc behaviour in a real window stay human checkpoint items.

### Task 1: Cheap drag, bounded memory, the Esc hand-off, PROGRESS updates, folded into sel.1 and sel.2
Language: rust
Files: crates/app/src/ui/selectable.rs, crates/app/src/rich_text.rs, crates/app/src/state.rs, crates/app/src/keys.rs (tests only, if the Esc test lives there), docs/accessibility.md, PROGRESS.md, docs/plans/pr105-review-fixes.progress.md
Depends on: none
Review: standard
Acceptance criteria:
- **Drag cost (fixup of `7d1f4bf`):**
  - `ShadowLine` keeps the spans it was laid out from, as computed once in `build_shadow`.
  - `quads_for` no longer calls `split_lines` (a `grep -n "split_lines" crates/app/src/ui/selectable.rs` shows it used only in `build_shadow` and in tests).
  - A line the range covers completely takes its rectangles from its shadow paragraph's own `span_bounds`, with no new paragraph.
  - Only a partly covered line (at most the first and the last) is laid out again, from its stored spans split by `split_for_selection`.
- **Drag cost, tests:**
  - A unit test on a block of several lines with a link, a pill and an empty line checks that the rectangles for a whole-block range and for a range that starts and ends mid-line equal the old algorithm's output, on the tests' tiny-skia renderer. The old algorithm (split every touched line and lay it out again) is kept as a test-only helper.
  - A test-only counter of the paragraphs that `quads_for` builds shows that a drag (press, then one `CursorMoved` per line) over a block of at least 50 hard lines builds at most 2 paragraphs per `CursorMoved`.
- **Memory:**
  - In `7d1f4bf`, `State::clear` sets `model` and `shadow` to `None` when `menu` is `None`.
  - In `79e7087`, `MenuOverlay::close` does the same when no selection remains.
  - Rig tests show that after a selection is cleared by a press outside or by Esc, the state holds no model or shadow, and that a new press in the same block still selects and copies correctly.
  - A right-click menu that is open keeps its model, so **Select all** still works (the existing menu tests pass).
- **`sync` comment (fixup of `7d1f4bf`):** the doc comment on `sync` says that the state belongs to the tree position, not the message, because the timeline column is unkeyed. A selection is dropped only when the text at that position changes. After the rows shift, a message with the same text ("ok", "+1") can therefore take over the highlight. This is accepted.
- **Esc (fixup of `79e7087`, plus `fixup=amend:` for its message body):**
  - `selectable_rich` takes an extra `on_escape: Option<M>` (with `M: Clone`).
  - The widget publishes it with `shell.publish` exactly when it captures an Esc that cleared a selection. `MenuOverlay::update` publishes it when an Esc closes the menu.
  - Nothing is published for an Esc the widget does not capture (no selection, no menu).
  - The three call sites in `rich_text.rs` pass `Some(Message::EscapeSpent)`.
  - New `Message::EscapeSpent` (doc comment) sets `App::escape_spent = true`.
  - The `keys.rs:559` branch skips the shortcut's Esc. Its comment says "the composer's binding or a message text selection used this Esc already".
- **Esc, tests:**
  - Rig tests collect the shell's messages:
    - Esc with a selection gives exactly one `on_escape` message and is captured;
    - Esc with an open menu gives exactly one and closes the menu;
    - Esc with neither gives none and is not captured.
  - An `App` test:
    - opens the switcher (or another layer that `on_escape` closes), sends `Message::EscapeSpent` and then `Message::Shortcut { shortcut: Escape, captured: true }`: the layer is still open;
    - a second captured Esc with no `EscapeSpent` closes it, so the flag is used once.
- **Esc, docs:**
  - `docs/accessibility.md`'s Esc order says that an Esc that clears a message text selection, or closes its right-click menu, does only that and closes no other layer.
  - `PROGRESS.md`: the checkpoint items that said a captured Esc also closes a dialog, switcher or panel ("only one selection at a time… Esc" and "Esc closes the menu…") now say it does not. They ask the human to check it with a dialog, the switcher and the room panel open. The "Say if you want…" sentence is removed, and the sel.2 "Behaviour" line mentions `EscapeSpent`.
- **`PROGRESS.md` (in `7d1f4bf`'s fixup, sel.1 lines only):**
  - Checkpoint 1 says that the highlight is the theme's primary colour at 40% alpha, not the theme's selection colour. It adds "links (also drawn in primary) stay readable on the highlight in the light, dark and a custom theme".
  - The "timeline does not slow down" item gains a measurement. The human compares CPU use while scrolling a long room of plain messages (and while loading back-pagination), on this branch against `main`, with a named tool (for example `perf stat`/`top` on the app process, or frame times). The numbers are recorded there. The item notes that plain bodies are now Advanced-shaped, and that `rich_text` 0.14 has no shaping setter.
  - The sel.1 "Behaviour" and "What changed" lines mention the edge-line-only drag layout and the dropped shadow.
  - Each `PROGRESS.md` hunk goes into the fixup of the commit that last changed those lines (`git blame`), so the autosquash does not conflict.
- **History:**
  - After `git rebase --autosquash 8df32f4` (non-interactive, for example `GIT_SEQUENCE_EDITOR=: git rebase -i --autosquash 8df32f4`), `git log --oneline 8df32f4..HEAD` shows the same five subjects as before, and no `fixup!`/`amend!` commits remain.
  - `git rebase --exec 'cargo clippy --workspace --all-targets -- -D warnings' 8df32f4` passes on every commit.
  - On the tip, `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` and `scripts/check-app-deps.sh` pass.
  - `git diff 2e206d7 HEAD --stat` lists only the files above, plus the ledger and this plan.
  - `grep -nE "tracing::|log::|println!|eprintln!" crates/app/src/ui/selectable.rs` finds nothing new.
- **Ledger:** `docs/plans/pr105-review-fixes.progress.md` records the checks that were run and the iced file:line citations (including the message-order citation above). It is committed as a `docs(plan)` commit after the rebase, not folded into the feature commits.

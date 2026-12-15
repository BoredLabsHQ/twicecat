# Message Text Selection Plan
Status: APPROVED

## Goal
Fix GitHub issue #94: message text in the timeline cannot be selected, so it cannot be copied. After this work the user can drag across a message's text to select it, double-click to select a word, and triple-click to select a line. Ctrl+C (Cmd+C on macOS) copies the selection, and a right-click on the selection opens a small menu with **Copy** and **Select all**. Formatting stays as it is today (bold, italics, links, pills, spoilers, code blocks), and links and spoilers still work when clicked. The work stays inside `crates/app` and adds no crate, feature or version change.

The work goes on the existing branch `feat/message-text-select`. There is one commit per task, type `feat`, scope `app`, with trailers `Step: sel.1` and `Step: sel.2` (AGENTS.md rule 5). Each commit updates `PROGRESS.md` (new sections "Message text selection steps" and "Message text selection human checkpoint") and the ledger `docs/plans/message-text-select.progress.md`.

### What exists today (surveyed at `0d7312d`)
- **How message bodies are drawn:**
  - `screens/timeline_pane.rs::body_widget` (line 731) draws a body with no formatted content as plain `text(shown)`, muted when `dim`.
  - Any other body goes through `rich_text::blocks_view` (`rich_text.rs:419`). That draws each paragraph as `rich_text(spans).on_link_click(Message::LinkClicked).wrapping(WordOrGlyph)` (`paragraph`, line 423), and each code block as `text(code).font(MONOSPACE)` (`code_block`, line 525). List markers, rules and the cut marker are separate widgets.
- **Copy today:** the hover bar's **Copy** button (`Message::CopyRequested`, `state.rs:1524`) copies the whole plain body through `copy_source`. That button stays as it is.
- **Hidden spoilers** are already a span whose text is `"Spoiler"` (`rich_text.rs:283-290`). The hidden text never reaches a span, so it can never be selected or copied.
- **Custom widgets:** the app already writes its own widgets on `iced::advanced`, with the `advanced` feature already on (`ui/focus_stop.rs`, `ui/press_spy.rs`, `ui/guard.rs`).
- **Global keys:** `keys.rs` binds no Ctrl+C. Shortcuts there get a `captured` flag (`keys.rs:449`).

### What iced 0.14 offers (checked in `~/.cargo/registry/src/*/iced_widget-0.14.2` and `iced_core-0.14.0`)
- **No selectable text widget.** `iced_widget-0.14.2/src` has no selectable `text` or `rich_text`. `text/rich.rs` handles only link hover and link clicks (`update`, lines 375-448), and it captures the left press only when the press is on a link.
- **`text_editor`** has selection, word and line clicks, and a Copy binding (`text_editor.rs:822`). But with no `on_action` it ignores every event (`update` returns at once, line 688). It also edits plain text only, with no spans or links. So using it read-only would mean a filtering `on_action`, one `text_editor::Content` per message kept in `App`, and losing all rich formatting.
- **What a custom widget can use** (`iced_core-0.14.0/src/text/paragraph.rs`): `Paragraph::with_spans` (line 17), `hit_test` (58), `hit_span` (63) and `span_bounds` (67). There is also `mouse::Click::new`/`kind` (`mouse/click.rs:43,71`), `clipboard::Kind::{Standard, Primary}` (`clipboard.rs:15`), `mouse::Interaction::Text` (`mouse/interaction.rs:16`) and `Widget::overlay` (`overlay.rs:85`).
- **A catch in `hit_test`:** the graphics implementation returns `Hit::CharOffset(cursor.index)` (`iced_graphics-0.14.0/src/text/paragraph.rs:262-266`). That is a **byte** offset inside one hard (`\n`-separated) line, and the line number is dropped. In a multi-line paragraph the offset is therefore ambiguous.

### Options considered
1. **Read-only `text_editor` for every message.** It gets a native-feeling selection quickly, but it removes all formatting (links, pills, spoilers, code styling), keeps one editor buffer per message in state, and changes the look of the timeline. Rejected.
2. **A "Select text" mode per message.** A hover-bar button swaps one message to a read-only `text_editor` showing the plain body. It is small and uses only stock widgets, but it is not what the issue asks for ("select text in messages with the mouse"): it takes two steps and a mode. Rejected as the main fix. It remains a fallback if option 3 fails the human checkpoint.
3. **Recommended: a custom `selectable_rich` widget in `crates/app/src/ui/`.**
   - It wraps the existing `rich_text` element: layout, drawing and link handling stay iced's own, so the look and the timeline's height measurement do not change.
   - It adds a drag selection on top. Hit testing and selection rectangles come from "shadow" paragraphs that the widget builds only after the user first presses in it.
   - It needs no new dependency, and it follows the pattern of `focus_stop.rs` and `press_spy.rs`.
4. **A third-party selectable-text crate.** I found none for iced 0.14 in the registry. Any crate would be a new dependency (AGENTS.md rule 3) and would replace the rich text drawing. Not pursued.

### Decisions
- **Unit of selection.** A selection lives inside one text block: one paragraph, one plain body or one code block. It cannot cross blocks or messages. Only one selection exists in the window at a time: a left press anywhere outside a widget clears that widget's selection.
- **Hard lines.** To avoid the ambiguous `hit_test` offset, the shadow model splits the spans at every `\n`. There is one shadow paragraph per hard line, laid out at the widget's width with the same size, font, line height and wrapping as the wrapped `rich_text`. A point is mapped to a line by the lines' cumulative heights, and then to a byte offset by that line's `hit_test`. The offset is clamped to a `char` boundary. A point above the block maps to the start; a point below it maps to the end.
- **Drawing the selection.** The selection quads are drawn under the text and the child is drawn on top, so text colours do not change. The quads come from `span_bounds`, using a shadow paragraph of each touched line whose spans are split at the selection ends. They are computed in `update`/`layout` (both get `&mut Tree`) and stored in the widget state, because `draw` only gets `&Tree`. The colour is the existing `theme::semantic(theme).selection` token (`theme.rs:180`, `accent-wash`), so custom themes follow it.
- **What is copied** is the displayed text of the selected spans, joined with `\n` between hard lines. That covers pill labels as displayed, `"Spoiler"` for a hidden spoiler, and emote prefixes as displayed. It is never the raw event body, and nothing is logged (AGENTS.md rule 6).
- **Links.** Events go to the wrapped `rich_text` first. When it captured the event (a press on a link or spoiler), no selection starts. Clicking a link opens it as before. A drag that starts on a link does not select; this is a known limitation.
- **Keys and the clipboard.**
  - Ctrl+C, or Cmd+C on macOS, writes the selection to `clipboard::Kind::Standard` only when this widget has a non-empty selection, and then captures the event.
  - Ending a drag or a double or triple click also writes the selection to `Kind::Primary` (the X11/Wayland middle-click convention).
  - Esc clears a selection.
  - The cursor is `Interaction::Text` over selectable text and keeps the child's pointer over links.
- **The state follows its content.** The widget state keeps a fingerprint of its spans' text. When the tree gives the state to a widget with different text (the timeline is not keyed, so items can shift), the selection and the shadow paragraphs are dropped.
- **Cost.** A widget nobody pressed builds no shadow paragraph, so the timeline's layout cost is unchanged. The shadow paragraphs are rebuilt only when the width or the text changes.
- **Context menu (Task 2).** It is the widget's own overlay, placed at the right-click point using the `translation` that `overlay()` receives, so it is correct inside the scrollable. It is drawn by hand (quads and text) with the kit's menu colours and has two entries:
  - **Copy:** enabled when there is a selection;
  - **Select all:** selects the block.

  A click outside the menu or Esc closes it. It needs no `App` state and no new `Message`.
- **Out of scope:** auto-scrolling while dragging past the viewport edge, touch selection, selecting across messages, and keyboard caret movement.

### Rules for every task (AGENTS.md)
- **Rule 2:** every iced API used is in the list above or is checked in the pinned registry source before use, and cited file:line in the ledger.
- **Rule 3:** no pinned version changes, and no new crate or feature.
- **Rule 4:** `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass.
- **Rule 7:** the change is in `crates/app` only, and `scripts/check-app-deps.sh` passes.
- **Rule 9:** rendering, mouse behaviour and the clipboard go on the human checkpoint:
  - selection alignment with the glyphs (including wrapped lines, emoji, CJK and right-to-left text);
  - Ctrl+C and middle-click paste on Linux X11 and Wayland, Windows and macOS;
  - links and spoilers still clicking;
  - the menu's placement in a scrolled timeline;
  - Esc order with the composer, dialogs and the room switcher;
  - no scroll jump.

### Task 1: Selectable message text (drag, word and line click, Ctrl+C)
Language: rust
Files: crates/app/src/ui/selectable.rs (new), crates/app/src/ui/mod.rs, crates/app/src/rich_text.rs, crates/app/src/screens/timeline_pane.rs, PROGRESS.md, docs/plans/message-text-select.progress.md
Depends on: none
Review: security — copies user-controlled message text to the system clipboard and must not copy hidden spoiler content
Acceptance criteria:
- The pure model in `ui/selectable.rs` is unit-tested without a renderer:
  - splitting spans into hard lines keeps every span's look and link, and maps each (line, byte offset) back to one offset in the block and the other way round;
  - a range given in either order is normalised;
  - the selected text of a range over several spans and lines equals the displayed substring, with lines joined by `\n`;
  - word selection at an offset picks the run of alphanumeric or `_` characters around it, and a single character otherwise;
  - line selection picks the hard line;
  - splitting spans at selection ends yields the selected part as its own span(s), with looks unchanged.
- Every offset function takes multi-byte text (emoji, CJK, combining marks, right-to-left) without panicking and always lands on a `char` boundary. A test runs every byte offset of such a string through it.
- A test builds the spans of a message with a hidden spoiler and shows that its selected text contains `"Spoiler"` and never the hidden text.
- `rich_text::paragraph`, `rich_text::code_block` and the plain-text branch of `timeline_pane::body_widget` build the new widget instead of bare `rich_text`/`text`:
  - links still publish `Message::LinkClicked`;
  - the dim body keeps the muted style;
  - the existing `rich_text` and `timeline_pane` tests pass unchanged;
  - `blocks_view` over every block kind (the existing `every_block_kind_builds_and_deep_nesting_is_cut`) still builds.
- The widget's `layout` returns exactly the wrapped child's node size. A test shows this by comparing it with the bare child on the same limits, using the renderer the existing view tests use.
- The widget writes to the clipboard only from a key press of Ctrl+C (Cmd+C on macOS) with a non-empty selection, or `Kind::Primary` at the end of a selection. A unit test on the extracted key-matching function covers the platform modifier rule, and `keys.rs` gains no Ctrl+C shortcut.
- No `tracing`/`log`/`println` call in `ui/selectable.rs` or in the changed code prints span text or selection text. A grep in the ledger shows this.
- The ledger cites file:line in the pinned registry source for every iced API used. `PROGRESS.md` lists the Task 1 human checkpoint items: selection alignment, wrapped and multi-line text, emoji, CJK and right-to-left text, Ctrl+C, middle-click paste, links and spoilers, the text cursor, one selection at a time, Esc, and no scroll jump.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` and `scripts/check-app-deps.sh` pass.

### Task 2: Right-click menu on selected text (Copy, Select all)
Language: rust
Files: crates/app/src/ui/selectable.rs, PROGRESS.md, docs/plans/message-text-select.progress.md
Depends on: Task 1
Review: standard
Acceptance criteria:
- A right press inside a selectable block opens the widget's overlay menu at the press point. The menu has **Copy** (enabled only with a non-empty selection) and **Select all**.
- **Copy** writes the selection to `Kind::Standard` and closes the menu. **Select all** selects the whole block and closes the menu.
- The pure parts are unit-tested:
  - the menu entries and whether each is enabled for a given selection;
  - the menu position, which is clamped so the menu stays inside the window bounds given to the overlay;
  - the hit test of a point to an entry.
- A left press outside the menu, or Esc, closes the menu. While the menu is open, the overlay captures the events it handles.
- Colours come from the kit or theme tokens used by `kit::menu_style`, with no literal colours, so custom themes apply.
- `PROGRESS.md` adds the Task 2 human checkpoint items:
  - the menu's placement in a scrolled timeline and near window edges;
  - Copy and Select all;
  - that Esc closes only the menu and does not also close the composer reply/edit mode or a dialog;
  - the look in the light, dark and custom themes.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` and `scripts/check-app-deps.sh` pass.

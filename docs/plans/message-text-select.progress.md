Task 1: implemented (sel.1), awaiting review
  files: crates/app/src/ui/selectable.rs (new), ui/mod.rs, rich_text.rs, screens/timeline_pane.rs, PROGRESS.md
  notes: shadow paragraphs per hard line (built on the first press, rebuilt on a width change in `layout`); the state drops itself when the spans' text changes (`Model::matches`, in `diff`, `layout` and `update`); copy text is the displayed text with pill margins (U+202F) trimmed; Esc is captured only when a selection exists; Ctrl+C is not captured when another widget already captured it.
  tests: pure model (lines, offsets, normalise, word, line, every byte offset of emoji/CJK/combining/RTL text, split at selection ends, key matching incl. non-Latin layouts); rich_text hidden-spoiler test; headless-renderer tests: layout equals the bare child's, drag and Ctrl+C write the clipboard only with a selection (Primary at drag end, Standard on copy), a drag from a link selects nothing, double click selects a word.
  grep: no tracing/log/println/dbg in ui/selectable.rs or in the changed lines (`grep -nE "tracing|log::|println|eprintln|dbg!"` over the file and the diff: no match).
  pinned API cites (iced 0.14.0 / iced_widget 0.14.2 / iced_core 0.14.0 / iced_graphics 0.14.0 in ~/.cargo/registry/src/*):
    - Paragraph::with_spans, hit_test, span_bounds, min_bounds: iced_core-0.14.0/src/text/paragraph.rs (trait; hit_test impl iced_graphics-0.14.0/src/text/paragraph.rs:262, span_bounds :299)
    - text::Text fields, Span fields (text, link, ...), Hit::CharOffset: iced_core-0.14.0/src/text.rs:20, :379, :250
    - text::Renderer::default_font/default_size: iced_core-0.14.0/src/text.rs:341,344
    - Rich layout (shaping Advanced, bounds = limits.max()): iced_widget-0.14.2/src/text/rich.rs:592-650; its update captures a press only on a link (rich.rs:375-448)
    - mouse::Click::new/kind, Kind::{Single,Double,Triple}: iced_core-0.14.0/src/mouse/click.rs:43,71,18
    - Clipboard::write, clipboard::Kind::{Standard,Primary}: iced_core-0.14.0/src/clipboard.rs:10,15
    - Modifiers::COMMAND, command(): iced_core-0.14.0/src/keyboard/modifiers.rs:39,80; Key::to_latin: keyboard/key.rs:60; keyboard::Event::KeyPressed fields: keyboard/event.rs:13
    - Cursor::position, position_in: iced_core-0.14.0/src/mouse/cursor.rs:19,40; Shell::capture_event/is_event_captured/request_redraw: shell.rs:49,61,66
    - Tree::new, diff_children: iced_core-0.14.0/src/widget/tree.rs:34,71
    - mouse::Interaction::Text: iced_core-0.14.0/src/mouse/interaction.rs

Task 1: complete (6df7367..f0623c6, gate ok, review PASS)
  notes: W1 one Esc clears the selection AND still reaches keys.rs on_escape (closes dialogs/panels); PROGRESS.md checkpoint text claims otherwise -> fix text in Task 2. W2 a press inside an overlay/modal that doesn't forward events leaves the selection (low impact) -> add to "one selection at a time" checkpoint. Suggestions: cache split_lines in quads_for; drop no-op `let _ = &shell;` in drive_with test helper. CHAR_W 8.2->7.8 judged sound (plain bodies now Advanced shaping).

Task 2: started

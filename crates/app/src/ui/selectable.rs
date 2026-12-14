//! Selectable message text: drag, word and line click, Ctrl+C.
//!
//! iced 0.14 has no selectable text (`iced_widget-0.14.2/src/text/rich.rs`
//! handles link clicks only), so [`selectable_rich`] wraps a `rich_text`
//! element and adds a selection on top. Layout, drawing and link clicks stay
//! the child's own: the node returned by `layout` is the child's node.
//!
//! Hit testing and the selection rectangles come from "shadow" paragraphs,
//! one per hard (`\n`-separated) line, built only after the user first
//! presses in the widget. `Paragraph::hit_test` returns a byte offset inside
//! one hard line and drops the line number
//! (`iced_graphics-0.14.0/src/text/paragraph.rs:262`), so the lines are laid
//! out one by one and mapped to block offsets by the pure [`Model`].
//!
//! A selection lives inside one block and only one exists in the window: a
//! left press anywhere outside a widget clears its selection. What is copied
//! is the displayed text (a hidden spoiler is the word "Spoiler"); nothing
//! here logs span or selection text.

use std::ops::Range;
use std::rc::Rc;

use iced::advanced::clipboard;
use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::widget::{Operation, tree::Tag};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::key::{Named, Physical};
use iced::keyboard::{self, Key, Modifiers};
use iced::widget::rich_text;
use iced::widget::text::{Alignment, LineHeight, Shaping, Span, Wrapping};
use iced::{Element, Event, Length, Pixels, Point, Rectangle, Size, Theme, Vector, alignment};

use crate::theme;
use crate::ui::tokens;

/// The narrow no-break space a pill carries on both sides of its label
/// (`rich_text::PILL_MARGIN`); it is layout, not text, and is never copied.
const PILL_MARGIN: char = '\u{202F}';

// ---- the pure model -------------------------------------------------------

/// The largest char boundary of `text` that is at most `i`.
pub fn floor_boundary(text: &str, i: usize) -> usize {
    let mut i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// The byte ranges of the hard lines of `text` (without the `\n`). There is
/// always at least one line.
pub fn line_ranges(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c == '\n' {
            out.push(start..i);
            start = i + 1;
        }
    }
    out.push(start..text.len());
    out
}

/// `span` without its link; links do not affect layout.
fn unlink<L>(span: &Span<'static, L>) -> Span<'static, ()> {
    Span {
        text: span.text.clone(),
        size: span.size,
        line_height: span.line_height,
        font: span.font,
        color: span.color,
        link: None,
        highlight: span.highlight,
        padding: span.padding,
        underline: span.underline,
        strikethrough: span.strikethrough,
    }
}

/// The (hard line, byte offset inside it) of the block offset `off`. A
/// position on a `\n` belongs to the line it ends.
pub fn to_line(text: &str, off: usize) -> (usize, usize) {
    let off = floor_boundary(text, off);
    let lines = line_ranges(text);
    let line = lines
        .iter()
        .position(|range| off <= range.end)
        .unwrap_or(lines.len() - 1);
    (line, off - lines[line].start)
}

/// The block offset of `local` bytes into hard line `line`. A local offset
/// past the end of the line stops at the end of the line, and a line past the
/// last is the end of the text.
pub fn from_line(text: &str, line: usize, local: usize) -> usize {
    let lines = line_ranges(text);
    let Some(range) = lines.get(line) else {
        return text.len();
    };
    floor_boundary(text, range.start.saturating_add(local).min(range.end))
}

/// `a` and `b` as a range, smaller end first.
pub fn normalise(a: usize, b: usize) -> Range<usize> {
    a.min(b)..a.max(b)
}

/// The text of a block as the user sees it, with the byte ranges of its
/// spans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    text: String,
    /// The byte range of each span, and whether it is a pill.
    parts: Vec<(Range<usize>, bool)>,
}

impl Model {
    /// The model of spans with the given displayed texts. `pills[i]` says
    /// that span `i` has a pill margin on each side.
    pub fn new<'t>(texts: impl IntoIterator<Item = &'t str>, pills: &[bool]) -> Self {
        let mut text = String::new();
        let mut parts = Vec::new();
        for (i, piece) in texts.into_iter().enumerate() {
            let start = text.len();
            text.push_str(piece);
            parts.push((start..text.len(), pills.get(i).copied().unwrap_or(false)));
        }
        Self { text, parts }
    }

    /// The model of `spans`.
    fn of_spans<L>(spans: &[Span<'static, L>], pills: &[bool]) -> Self {
        Self::new(spans.iter().map(|span| span.text.as_ref()), pills)
    }

    /// The whole displayed text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether `spans` still show exactly this text.
    fn matches<L>(&self, spans: &[Span<'static, L>]) -> bool {
        spans.len() == self.parts.len()
            && spans
                .iter()
                .zip(&self.parts)
                .all(|(span, (range, _))| self.text[range.clone()] == *span.text)
    }

    /// The displayed text of `range` (either order is fine; offsets are
    /// clamped to char boundaries): lines are joined with `\n` and the pill
    /// margins are left out.
    pub fn selected_text(&self, range: Range<usize>) -> String {
        let range = normalise(range.start, range.end);
        let lo = floor_boundary(&self.text, range.start);
        let hi = floor_boundary(&self.text, range.end);
        let mut out = String::new();
        for (part, pill) in &self.parts {
            let from = part.start.max(lo);
            let to = part.end.min(hi);
            if from >= to {
                continue;
            }
            let piece = &self.text[from..to];
            out.push_str(if *pill {
                piece.trim_matches(PILL_MARGIN)
            } else {
                piece
            });
        }
        out
    }

    /// The word around `off`: the run of alphanumeric or `_` characters
    /// touching it (the character at `off` first, then the one before), or a
    /// single character when there is none.
    pub fn word_at(&self, off: usize) -> Range<usize> {
        let text = &self.text;
        let off = floor_boundary(text, off);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let after = text[off..].chars().next();
        let before = text[..off].chars().next_back();
        let anchor = match (after, before) {
            (Some(c), _) if is_word(c) => off,
            (_, Some(c)) if is_word(c) => off - c.len_utf8(),
            (Some(_), _) => return off..off + after.map_or(0, char::len_utf8),
            (None, Some(c)) => return off - c.len_utf8()..off,
            (None, None) => return off..off,
        };
        let mut start = anchor;
        while let Some(c) = text[..start].chars().next_back().filter(|c| is_word(*c)) {
            start -= c.len_utf8();
        }
        let mut end = anchor;
        while let Some(c) = text[end..].chars().next().filter(|c| is_word(*c)) {
            end += c.len_utf8();
        }
        start..end
    }

    /// The hard line around `off`.
    pub fn line_at(&self, off: usize) -> Range<usize> {
        let (line, _) = to_line(&self.text, off);
        line_ranges(&self.text).swap_remove(line)
    }
}

/// `spans` cut at every `\n`: one list of spans per hard line (`\n`s are
/// dropped). Every piece keeps its span's look and link. The result has as
/// many lines as [`line_ranges`] of the joined text.
pub fn split_lines<L: Clone>(spans: &[Span<'static, L>]) -> Vec<Vec<Span<'static, L>>> {
    let mut lines = vec![Vec::new()];
    for span in spans {
        for (i, piece) in span.text.split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            if !piece.is_empty() {
                let mut cut = span.clone();
                cut.text = piece.to_owned().into();
                if let Some(line) = lines.last_mut() {
                    line.push(cut);
                }
            }
        }
    }
    lines
}

/// The spans of one line cut at the ends of `selected` (offsets inside the
/// line): each piece comes with whether it is selected. Looks are unchanged.
pub fn split_for_selection<L: Clone>(
    line: &[Span<'static, L>],
    selected: Range<usize>,
) -> Vec<(Span<'static, L>, bool)> {
    let mut out = Vec::new();
    let mut at = 0;
    for span in line {
        let text = span.text.as_ref();
        let start = at;
        at += text.len();
        let lo = floor_boundary(text, selected.start.clamp(start, at) - start);
        let hi = floor_boundary(text, selected.end.clamp(start, at) - start).max(lo);
        for (range, on) in [(0..lo, false), (lo..hi, true), (hi..text.len(), false)] {
            if range.is_empty() {
                continue;
            }
            let mut cut = span.clone();
            cut.text = text[range].to_owned().into();
            out.push((cut, on));
        }
    }
    out
}

/// Whether a key press is the platform's copy shortcut: Ctrl+C (Cmd+C on
/// macOS), with no Shift and no Alt. A letter that is not Latin falls back to
/// the physical key, so it works on other layouts.
pub fn is_copy_key(key: &Key, physical: Physical, modifiers: Modifiers) -> bool {
    modifiers.command()
        && !modifiers.shift()
        && !modifiers.alt()
        && key
            .to_latin(physical)
            .is_some_and(|c| c.eq_ignore_ascii_case(&'c'))
}

/// Whether a key press is the Esc the app's shortcut listener acts on: plain
/// and not an auto-repeat (`keys.rs`). Any other Esc is left alone: no
/// shortcut follows it, so a published `on_escape` would be taken for the
/// next plain Esc.
fn is_escape_key(key: &Key, modifiers: Modifiers, repeat: bool) -> bool {
    *key == Key::Named(Named::Escape) && modifiers.is_empty() && !repeat
}

// ---- the context menu (pure parts) ----------------------------------------

/// An entry of the right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// Copy the selection.
    Copy,
    /// Select the whole block.
    SelectAll,
}

/// The entries, top to bottom.
pub const ENTRIES: [Entry; 2] = [Entry::Copy, Entry::SelectAll];

impl Entry {
    /// The label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy",
            Self::SelectAll => "Select all",
        }
    }

    /// Whether the entry can be used when the block has (or has not) a
    /// non-empty selection.
    pub const fn enabled(self, has_selection: bool) -> bool {
        match self {
            Self::Copy => has_selection,
            Self::SelectAll => true,
        }
    }
}

/// Width of the menu.
const MENU_WIDTH: f32 = 160.0;
/// Height of one row.
const ROW_HEIGHT: f32 = 32.0;
/// Space between the menu's edge and its rows.
const MENU_PAD: f32 = tokens::XS;

/// The menu's size.
pub fn menu_size() -> Size {
    Size::new(
        MENU_WIDTH,
        ROW_HEIGHT * ENTRIES.len() as f32 + 2.0 * MENU_PAD,
    )
}

/// Where the menu goes: at `anchor`, moved so it stays inside `window`
/// (and pinned to the top left corner when it does not fit).
pub fn menu_position(anchor: Point, size: Size, window: Size) -> Point {
    let fit = |at: f32, extent: f32, room: f32| at.min(room - extent).max(0.0);
    Point::new(
        fit(anchor.x, size.width, window.width),
        fit(anchor.y, size.height, window.height),
    )
}

/// The row of entry `index` in a menu at `menu`.
pub fn row_bounds(menu: Rectangle, index: usize) -> Rectangle {
    Rectangle {
        x: menu.x + MENU_PAD,
        y: menu.y + MENU_PAD + ROW_HEIGHT * index as f32,
        width: menu.width - 2.0 * MENU_PAD,
        height: ROW_HEIGHT,
    }
}

/// The entry under `point` in a menu at `menu`.
pub fn entry_at(menu: Rectangle, point: Point) -> Option<Entry> {
    ENTRIES
        .into_iter()
        .enumerate()
        .find(|(i, _)| row_bounds(menu, *i).contains(point))
        .map(|(_, entry)| entry)
}

/// The colour of selected text: the theme's accent, see-through so that the
/// row's own background (hover, mention) still shows. `Semantic::selection` is
/// a wash that is nearly the hover background, so it cannot mark text.
fn highlight(theme: &Theme) -> iced::Color {
    iced::Color {
        a: 0.4,
        ..theme.palette().primary
    }
}

// ---- the widget -----------------------------------------------------------

type Paragraph = <iced::Renderer as text::Renderer>::Paragraph;

#[cfg(test)]
thread_local! {
    /// How many paragraphs this thread has laid out (tests only).
    static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How the child text is set. The shadow paragraphs use the same values.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// Text size; the renderer's default when `None`.
    pub size: Option<Pixels>,
    /// Font; the renderer's default when `None`.
    pub font: Option<iced::Font>,
    /// Wrapping.
    pub wrapping: Wrapping,
    /// Draw in the muted colour.
    pub muted: bool,
}

/// `spans` as selectable text. `pills[i]` says that span `i` is a pill (its
/// text has a margin on each side that is not copied). `on_link_click`
/// is the child's, as in `rich_text`. `on_escape` is published when an Esc
/// clears the selection or closes the menu, so that the app does not let the
/// same Esc also close a dialog, panel or the switcher.
pub fn selectable_rich<'a, Link, M>(
    spans: Vec<Span<'static, Link>>,
    pills: Vec<bool>,
    params: Params,
    on_link_click: impl Fn(Link) -> M + 'a,
    on_escape: Option<M>,
) -> Element<'a, M>
where
    Link: Clone + 'static,
    M: Clone + 'a,
{
    let spans: Rc<[Span<'static, Link>]> = spans.into();
    let mut rich = rich_text(Rc::clone(&spans))
        .on_link_click(on_link_click)
        .wrapping(params.wrapping)
        .width(Length::Fill);
    if let Some(size) = params.size {
        rich = rich.size(size);
    }
    if let Some(font) = params.font {
        rich = rich.font(font);
    }
    if params.muted {
        rich = rich.style(crate::ui::kit::muted);
    }
    Element::new(Selectable {
        child: rich.into(),
        spans,
        pills,
        params,
        on_escape,
    })
}

struct Selectable<'a, Link, M> {
    child: Element<'a, M>,
    spans: Rc<[Span<'static, Link>]>,
    pills: Vec<bool>,
    params: Params,
    /// Published when this widget used an Esc (selection cleared or menu
    /// closed).
    on_escape: Option<M>,
}

/// One shadow line.
struct ShadowLine {
    /// Where the line is in the block text.
    range: Range<usize>,
    top: f32,
    height: f32,
    /// The spans `paragraph` was laid out from (one blank span for an empty
    /// line), kept so that a drag lays out only its two edge lines again.
    /// Links do not affect layout, so they are dropped.
    spans: Vec<Span<'static, ()>>,
    paragraph: Paragraph,
}

struct Shadow {
    width: f32,
    lines: Vec<ShadowLine>,
}

#[derive(Default)]
struct State {
    model: Option<Model>,
    shadow: Option<Shadow>,
    /// Anchor and head of the selection, as block offsets.
    selection: Option<(usize, usize)>,
    dragging: bool,
    last_click: Option<mouse::Click>,
    /// Selection rectangles, relative to the widget.
    quads: Vec<Rectangle>,
    /// Where the context menu is open, relative to the widget.
    menu: Option<Point>,
}

impl State {
    fn range(&self) -> Option<Range<usize>> {
        self.selection
            .map(|(a, b)| normalise(a, b))
            .filter(|range| !range.is_empty())
    }

    fn clear(&mut self) -> bool {
        let had = self.selection.is_some() || !self.quads.is_empty();
        self.selection = None;
        self.dragging = false;
        self.quads.clear();
        if self.menu.is_none() {
            // `ensure_shadow` rebuilds both on the next press; keeping them
            // would grow the tree state of every block ever pressed.
            self.model = None;
            self.shadow = None;
        }
        had
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

impl<Link: Clone + 'static, M> Selectable<'_, Link, M> {
    fn paragraph<L>(
        &self,
        renderer: &iced::Renderer,
        spans: &[Span<'static, L>],
        width: f32,
    ) -> Paragraph {
        #[cfg(test)]
        BUILT.with(|built| built.set(built.get() + 1));
        Paragraph::with_spans(text::Text {
            content: spans,
            bounds: Size::new(width, f32::INFINITY),
            size: self.params.size.unwrap_or_else(|| renderer.default_size()),
            line_height: LineHeight::default(),
            font: self.params.font.unwrap_or_else(|| renderer.default_font()),
            align_x: Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: Shaping::Advanced,
            wrapping: self.params.wrapping,
        })
    }

    /// A single blank span, to give an empty line its height.
    fn blank(&self) -> Vec<Span<'static, ()>> {
        let mut span = self.spans.first().map(unlink).unwrap_or_default();
        span.text = " ".into();
        vec![span]
    }

    fn build_shadow(&self, renderer: &iced::Renderer, model: &Model, width: f32) -> Shadow {
        let ranges = line_ranges(model.text());
        let mut top = 0.0;
        let lines = split_lines(&self.spans)
            .into_iter()
            .zip(ranges)
            .map(|(spans, range)| {
                let spans = if spans.is_empty() {
                    self.blank()
                } else {
                    spans.iter().map(unlink).collect()
                };
                let paragraph = self.paragraph(renderer, &spans, width);
                let height = paragraph.min_bounds().height;
                let line = ShadowLine {
                    range,
                    top,
                    height,
                    spans,
                    paragraph,
                };
                top += height;
                line
            })
            .collect();
        Shadow { width, lines }
    }

    /// The block offset under `point` (relative to the widget).
    fn offset_at(shadow: &Shadow, model: &Model, point: Point) -> usize {
        let text = model.text();
        let Some(first) = shadow.lines.first() else {
            return 0;
        };
        if point.y < first.top {
            return 0;
        }
        let Some(line) = shadow
            .lines
            .iter()
            .find(|line| point.y < line.top + line.height)
        else {
            return text.len();
        };
        let local = Point::new(point.x, point.y - line.top);
        match line.paragraph.hit_test(local) {
            Some(text::Hit::CharOffset(i)) => {
                let line_text = &text[line.range.clone()];
                line.range.start + floor_boundary(line_text, i)
            }
            None if point.x <= 0.0 => line.range.start,
            None => line.range.end,
        }
    }

    /// The rectangles of `range`, relative to the widget.
    fn quads_for(
        &self,
        renderer: &iced::Renderer,
        shadow: &Shadow,
        range: &Range<usize>,
    ) -> Vec<Rectangle> {
        let mut out = Vec::new();
        for line in &shadow.lines {
            let lo = range.start.max(line.range.start);
            let hi = range.end.min(line.range.end);
            if lo >= hi {
                continue;
            }
            if lo == line.range.start && hi == line.range.end {
                // A whole line: its shadow paragraph already has the layout.
                for i in 0..line.spans.len() {
                    out.extend(
                        line.paragraph
                            .span_bounds(i)
                            .into_iter()
                            .map(|rect| Rectangle {
                                y: rect.y + line.top,
                                ..rect
                            }),
                    );
                }
                continue;
            }
            // Only the edge lines of a drag are laid out again.
            let parts =
                split_for_selection(&line.spans, lo - line.range.start..hi - line.range.start);
            let spans: Vec<_> = parts.iter().map(|(span, _)| span.clone()).collect();
            let paragraph = self.paragraph(renderer, &spans, shadow.width);
            for (i, (_, on)) in parts.iter().enumerate() {
                if !on {
                    continue;
                }
                out.extend(paragraph.span_bounds(i).into_iter().map(|rect| Rectangle {
                    y: rect.y + line.top,
                    ..rect
                }));
            }
        }
        out
    }

    /// Builds the model and the shadow paragraphs, if they are missing or
    /// were laid out for another width.
    fn ensure_shadow(&self, state: &mut State, renderer: &iced::Renderer, width: f32) {
        let model = state
            .model
            .get_or_insert_with(|| Model::of_spans(&self.spans, &self.pills));
        if state
            .shadow
            .as_ref()
            .is_none_or(|s| (s.width - width).abs() > f32::EPSILON)
        {
            state.shadow = Some(self.build_shadow(renderer, model, width));
        }
    }

    /// Drops what no longer fits the spans.
    ///
    /// The state belongs to the tree position, not to the message: the
    /// timeline column is unkeyed, so after the rows shift a message with
    /// the same text ("ok", "+1") can take over a neighbour's state, and
    /// with it the highlight. A selection is dropped only when the text at
    /// this position changes. This is accepted.
    fn sync(&self, state: &mut State) {
        if state
            .model
            .as_ref()
            .is_some_and(|model| !model.matches(&self.spans))
        {
            state.reset();
        }
    }

    fn refresh_quads(&self, renderer: &iced::Renderer, state: &mut State) {
        state.quads = match (state.range(), &state.shadow) {
            (Some(range), Some(shadow)) => self.quads_for(renderer, shadow, &range),
            _ => Vec::new(),
        };
    }

    fn selected(state: &State) -> Option<String> {
        let model = state.model.as_ref()?;
        let range = state.range()?;
        Some(model.selected_text(range))
    }
}

impl<Link: Clone + 'static, M: Clone> Widget<M, Theme, iced::Renderer> for Selectable<'_, Link, M> {
    fn tag(&self) -> Tag {
        Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.child)]
    }

    fn diff(&self, tree: &mut Tree) {
        self.sync(tree.state.downcast_mut::<State>());
        tree.diff_children(std::slice::from_ref(&self.child));
    }

    fn size(&self) -> Size<Length> {
        self.child.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.child.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = self
            .child
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        let state = tree.state.downcast_mut::<State>();
        self.sync(state);
        let width = node.size().width;
        if let (Some(model), Some(shadow)) = (&state.model, &state.shadow)
            && (shadow.width - width).abs() > f32::EPSILON
        {
            state.shadow = Some(self.build_shadow(renderer, model, width));
            self.refresh_quads(renderer, state);
        }
        node
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let state = tree.state.downcast_ref::<State>();
        let origin = layout.position();
        let color = highlight(theme);
        for rect in &state.quads {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: rect.x + origin.x,
                        y: rect.y + origin.y,
                        ..*rect
                    },
                    ..renderer::Quad::default()
                },
                color,
            );
        }
        self.child.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.child
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let captured_before = shell.is_event_captured();
        self.child.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let state = tree.state.downcast_mut::<State>();
        self.sync(state);
        let bounds = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                match cursor.position_in(bounds) {
                    Some(point) if !captured_before && !shell.is_event_captured() => {
                        self.press(state, renderer, clipboard, point, bounds.width);
                        shell.request_redraw();
                    }
                    // A press on a link or spoiler, or anywhere else.
                    _ => {
                        if state.clear() {
                            shell.request_redraw();
                        }
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                match cursor.position_in(bounds) {
                    Some(point) if !captured_before && !shell.is_event_captured() => {
                        self.ensure_shadow(state, renderer, bounds.width);
                        state.dragging = false;
                        state.menu = Some(point);
                        shell.capture_event();
                        shell.request_redraw();
                    }
                    // Another block takes the right press: this selection ends.
                    _ => {
                        if state.clear() {
                            shell.request_redraw();
                        }
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                if let (Some(position), Some(model), Some(shadow)) =
                    (cursor.position(), &state.model, &state.shadow)
                {
                    let point = position - Vector::new(bounds.x, bounds.y);
                    let head = Self::offset_at(shadow, model, point);
                    if let Some((anchor, old)) = state.selection
                        && old != head
                    {
                        state.selection = Some((anchor, head));
                        self.refresh_quads(renderer, state);
                        shell.request_redraw();
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.dragging => {
                state.dragging = false;
                if let Some(selected) = Self::selected(state) {
                    clipboard.write(clipboard::Kind::Primary, selected);
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                repeat,
                ..
            }) if !shell.is_event_captured() && state.range().is_some() => {
                if is_copy_key(key, *physical_key, *modifiers) {
                    if let Some(selected) = Self::selected(state) {
                        clipboard.write(clipboard::Kind::Standard, selected);
                        shell.capture_event();
                    }
                } else if is_escape_key(key, *modifiers, *repeat) {
                    state.clear();
                    if let Some(message) = &self.on_escape {
                        shell.publish(message.clone());
                    }
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let inner = self.child.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        );
        if inner == mouse::Interaction::None && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            inner
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        if let Some(anchor) = tree.state.downcast_ref::<State>().menu {
            let origin = layout.position() + translation + Vector::new(anchor.x, anchor.y);
            return Some(overlay::Element::new(Box::new(MenuOverlay {
                owner: &*self,
                state: tree.state.downcast_mut::<State>(),
                origin,
            })));
        }
        self.child.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<Link: Clone + 'static, M> Selectable<'_, Link, M> {
    /// A left press inside the widget that nothing captured.
    fn press(
        &self,
        state: &mut State,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        point: Point,
        width: f32,
    ) {
        self.ensure_shadow(state, renderer, width);
        let (Some(model), Some(shadow)) = (&state.model, &state.shadow) else {
            return;
        };
        let click = mouse::Click::new(point, mouse::Button::Left, state.last_click);
        state.last_click = Some(click);
        let off = Self::offset_at(shadow, model, point);
        match click.kind() {
            mouse::click::Kind::Single => {
                state.selection = Some((off, off));
                state.dragging = true;
            }
            mouse::click::Kind::Double | mouse::click::Kind::Triple => {
                let range = if click.kind() == mouse::click::Kind::Double {
                    model.word_at(off)
                } else {
                    model.line_at(off)
                };
                state.selection = Some((range.start, range.end));
                state.dragging = false;
            }
        }
        self.refresh_quads(renderer, state);
        if !state.dragging
            && let Some(selected) = Self::selected(state)
        {
            clipboard.write(clipboard::Kind::Primary, selected);
        }
    }
}

/// The right-click menu, drawn over the window at the press point.
struct MenuOverlay<'b, 'a, Link, M> {
    owner: &'b Selectable<'a, Link, M>,
    state: &'b mut State,
    /// The press point in window coordinates (scroll offset included).
    origin: Point,
}

impl<Link: Clone + 'static, M> MenuOverlay<'_, '_, Link, M> {
    fn has_selection(&self) -> bool {
        self.state.range().is_some()
    }

    fn close(&mut self) {
        self.state.menu = None;
        if self.state.selection.is_none() {
            // As in `State::clear`: nothing left to keep the paragraphs for.
            self.state.model = None;
            self.state.shadow = None;
        }
    }

    fn activate(&mut self, entry: Entry, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard) {
        match entry {
            Entry::Copy => {
                if let Some(selected) = Selectable::<Link, M>::selected(self.state) {
                    clipboard.write(clipboard::Kind::Standard, selected);
                }
            }
            Entry::SelectAll => {
                let Some(len) = self.state.model.as_ref().map(|model| model.text().len()) else {
                    return;
                };
                self.state.selection = Some((0, len));
                self.state.dragging = false;
                self.owner.refresh_quads(renderer, self.state);
                if let Some(selected) = Selectable::<Link, M>::selected(self.state) {
                    clipboard.write(clipboard::Kind::Primary, selected);
                }
            }
        }
        self.close();
    }
}

impl<Link: Clone + 'static, M: Clone> overlay::Overlay<M, Theme, iced::Renderer>
    for MenuOverlay<'_, '_, Link, M>
{
    fn layout(&mut self, _renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        let size = menu_size();
        layout::Node::new(size).move_to(menu_position(self.origin, size, bounds))
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        use iced::advanced::Renderer as _;
        let sem = theme::semantic(theme);
        let menu = layout.bounds();
        renderer.fill_quad(
            renderer::Quad {
                bounds: menu,
                border: iced::Border {
                    color: sem.border,
                    width: 1.0,
                    ..iced::border::rounded(tokens::MEDIUM)
                },
                ..renderer::Quad::default()
            },
            sem.surface_raised,
        );
        let has_selection = self.has_selection();
        for (i, entry) in ENTRIES.into_iter().enumerate() {
            let row = row_bounds(menu, i);
            let enabled = entry.enabled(has_selection);
            if enabled && cursor.is_over(row) {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: row,
                        border: iced::border::rounded(tokens::SMALL),
                        ..renderer::Quad::default()
                    },
                    sem.selection,
                );
            }
            let color = if enabled {
                theme.palette().text
            } else {
                sem.muted
            };
            renderer.fill_text(
                text::Text {
                    content: entry.label().to_owned(),
                    bounds: row.size(),
                    size: Pixels(tokens::BODY),
                    line_height: LineHeight::default(),
                    font: renderer.default_font(),
                    align_x: Alignment::Default,
                    align_y: alignment::Vertical::Center,
                    shaping: Shaping::Advanced,
                    wrapping: Wrapping::None,
                },
                Point::new(row.x + tokens::S, row.center_y()),
                color,
                row,
            );
        }
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
    ) {
        let menu = layout.bounds();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                if cursor.is_over(menu) {
                    if *button == mouse::Button::Left
                        && let Some(entry) = cursor.position().and_then(|at| entry_at(menu, at))
                        && entry.enabled(self.has_selection())
                    {
                        self.activate(entry, renderer, clipboard);
                    }
                    shell.capture_event();
                } else {
                    self.close();
                    // The click that dismisses the menu does nothing else.
                    if *button == mouse::Button::Left {
                        shell.capture_event();
                    }
                }
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => shell.request_redraw(),
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat,
                ..
            }) if is_escape_key(key, *modifiers, *repeat) => {
                self.close();
                if let Some(message) = &self.owner.on_escape {
                    shell.publish(message.clone());
                }
                shell.capture_event();
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let menu = layout.bounds();
        let enabled = cursor
            .position()
            .and_then(|at| entry_at(menu, at))
            .is_some_and(|entry| entry.enabled(self.has_selection()));
        if enabled {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::widget::Tree;
    use iced::widget::text::Span;

    const TRICKY: &str =
        "a\u{1F600}b\n\u{4E2D}\u{6587} e\u{301}\n\u{5E9}\u{5DC}\u{5D5}\u{5DD}\n\n_x_1";

    fn sp(text: &str) -> Span<'static, u8> {
        Span::new(text.to_owned()).link(7u8)
    }

    #[test]
    fn lines_are_split_on_newlines_and_offsets_round_trip() {
        let text = "ab\ncd\n\nef";
        let lines = line_ranges(text);
        assert_eq!(lines, vec![0..2, 3..5, 6..6, 7..9]);
        for off in 0..=text.len() {
            let (line, local) = to_line(text, off);
            assert_eq!(
                from_line(text, line, local),
                off.min(lines[line].end.max(off))
            );
        }
        assert_eq!(to_line(text, 4), (1, 1));
        assert_eq!(from_line(text, 3, 1), 8);
        // A local offset past the line end stops at the line end.
        assert_eq!(from_line(text, 0, 99), 2);
        // A line past the last stops at the end of the text.
        assert_eq!(from_line(text, 99, 0), text.len());
    }

    #[test]
    fn a_range_in_either_order_is_normalised() {
        assert_eq!(normalise(5, 2), 2..5);
        assert_eq!(normalise(2, 5), 2..5);
        assert_eq!(normalise(3, 3), 3..3);
    }

    #[test]
    fn selected_text_spans_several_spans_and_lines() {
        let model = Model::new(["he", "llo\nwor", "ld"], &[false; 3]);
        assert_eq!(model.text(), "hello\nworld");
        assert_eq!(model.selected_text(1..9), "ello\nwor");
        assert_eq!(model.selected_text(Range { start: 9, end: 1 }), "ello\nwor");
        assert_eq!(model.selected_text(4..4), "");
        assert_eq!(model.selected_text(0..99), "hello\nworld");
    }

    #[test]
    fn a_pill_margin_is_not_copied() {
        let label = format!("{PILL_MARGIN}@bob{PILL_MARGIN}");
        let model = Model::new(["hi ", label.as_str(), "!"], &[false, true, false]);
        assert_eq!(model.selected_text(0..model.text().len()), "hi @bob!");
    }

    #[test]
    fn word_selection_picks_the_alphanumeric_run() {
        let model = Model::new(["foo_bar baz, qux"], &[false]);
        assert_eq!(model.word_at(1), 0..7);
        assert_eq!(model.word_at(7), 0..7); // just after the word
        assert_eq!(model.word_at(8), 8..11);
        assert_eq!(model.word_at(11), 8..11);
        // A space or punctuation between two non-words is one character.
        let model = Model::new(["a, b"], &[false]);
        assert_eq!(model.word_at(2), 2..3);
        assert_eq!(model.word_at(99), 3..4);
        assert_eq!(Model::new([""], &[false]).word_at(0), 0..0);
    }

    #[test]
    fn line_selection_picks_the_hard_line() {
        let model = Model::new(["ab\ncd\n\nef"], &[false]);
        assert_eq!(model.line_at(0), 0..2);
        assert_eq!(model.line_at(2), 0..2);
        assert_eq!(model.line_at(4), 3..5);
        assert_eq!(model.line_at(6), 6..6);
        assert_eq!(model.line_at(99), 7..9);
    }

    #[test]
    fn every_offset_function_survives_multi_byte_text() {
        let model = Model::new([TRICKY], &[false]);
        let text = model.text();
        let len = text.len();
        for i in 0..=len + 2 {
            assert!(text.is_char_boundary(floor_boundary(text, i)));
            let (line, local) = to_line(text, i);
            assert!(text.is_char_boundary(from_line(text, line, local)));
            for range in [model.word_at(i), model.line_at(i)] {
                assert!(text.is_char_boundary(range.start));
                assert!(text.is_char_boundary(range.end));
                assert!(range.start <= range.end);
            }
            for j in 0..=len + 2 {
                let picked = model.selected_text(i..j);
                assert!(text.contains(&picked) || picked.is_empty());
            }
        }
    }

    #[test]
    fn spans_split_into_hard_lines_keep_their_look_and_link() {
        let spans = vec![
            Span::new("ab\ncd".to_owned()).link(1u8).underline(true),
            Span::new("e\n".to_owned()).link(2u8),
            Span::new("\nf".to_owned()),
        ];
        let lines = split_lines(&spans);
        assert_eq!(lines.len(), 4);
        let texts: Vec<Vec<&str>> = lines
            .iter()
            .map(|l| l.iter().map(|s| s.text.as_ref()).collect())
            .collect();
        assert_eq!(texts, vec![vec!["ab"], vec!["cd", "e"], vec![], vec!["f"]]);
        assert_eq!(lines[0][0].link, Some(1));
        assert!(lines[0][0].underline && lines[1][0].underline);
        assert_eq!(lines[1][1].link, Some(2));
        assert_eq!(lines[3][0].link, None);
        let joined = spans.iter().map(|s| s.text.as_ref()).collect::<String>();
        assert_eq!(lines.len(), line_ranges(&joined).len());
    }

    #[test]
    fn splitting_at_selection_ends_isolates_the_selected_part() {
        let line = vec![
            sp("hello "),
            Span::new("big".to_owned()).link(9u8),
            sp(" world"),
        ];
        let parts = split_for_selection(&line, 3..11);
        let shown: Vec<(&str, bool)> = parts.iter().map(|(s, on)| (s.text.as_ref(), *on)).collect();
        assert_eq!(
            shown,
            vec![
                ("hel", false),
                ("lo ", true),
                ("big", true),
                (" w", true),
                ("orld", false)
            ]
        );
        assert_eq!(parts[2].0.link, Some(9));
        assert_eq!(parts[1].0.link, Some(7));
        // Nothing selected: the spans stay whole and unselected.
        let parts = split_for_selection(&line, 4..4);
        assert!(parts.iter().all(|(_, on)| !on));
        assert_eq!(
            parts
                .iter()
                .map(|(s, _)| s.text.as_ref())
                .collect::<String>(),
            "hello big world"
        );
        // Every range over multi-byte text lands on boundaries.
        let line = vec![sp("a\u{1F600}\u{4E2D}e\u{301}")];
        for a in 0..12 {
            for b in 0..12 {
                let _ = split_for_selection(&line, normalise(a, b));
            }
        }
    }

    #[test]
    fn copy_key_needs_the_platform_modifier_and_nothing_else() {
        use iced::keyboard::{Key, Modifiers, key::Physical};
        let c = Key::Character("c".into());
        let physical = Physical::Unidentified(iced::keyboard::key::NativeCode::Unidentified);
        assert!(is_copy_key(&c, physical, Modifiers::COMMAND));
        assert!(is_copy_key(
            &Key::Character("C".into()),
            physical,
            Modifiers::COMMAND
        ));
        assert!(!is_copy_key(&c, physical, Modifiers::empty()));
        assert!(!is_copy_key(
            &c,
            physical,
            Modifiers::COMMAND | Modifiers::SHIFT
        ));
        assert!(!is_copy_key(
            &c,
            physical,
            Modifiers::COMMAND | Modifiers::ALT
        ));
        assert!(!is_copy_key(
            &Key::Character("v".into()),
            physical,
            Modifiers::COMMAND
        ));
        // The other modifier of the other platform does not count.
        let other = if cfg!(target_os = "macos") {
            Modifiers::CTRL
        } else {
            Modifiers::LOGO
        };
        assert!(!is_copy_key(&c, physical, other));
    }

    #[test]
    fn a_non_latin_layout_still_copies_by_the_physical_key() {
        use iced::keyboard::{
            Key, Modifiers,
            key::{Code, Physical},
        };
        let cyrillic = Key::Character("\u{441}".into());
        assert!(is_copy_key(
            &cyrillic,
            Physical::Code(Code::KeyC),
            Modifiers::COMMAND
        ));
        assert!(!is_copy_key(
            &cyrillic,
            Physical::Code(Code::KeyV),
            Modifiers::COMMAND
        ));
    }

    // ---- the widget, driven without a window ----

    #[derive(Default)]
    struct Recorder(Vec<(clipboard::Kind, String)>);

    impl Clipboard for Recorder {
        fn read(&self, _kind: clipboard::Kind) -> Option<String> {
            None
        }
        fn write(&mut self, kind: clipboard::Kind, contents: String) {
            self.0.push((kind, contents));
        }
    }

    fn renderer() -> iced::Renderer {
        use iced::advanced::renderer::Headless;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a current-thread runtime");
        runtime
            .block_on(iced::Renderer::new(
                iced::Font::DEFAULT,
                Pixels(16.0),
                Some("tiny-skia"),
            ))
            .expect("the headless tiny-skia renderer is not available")
    }

    fn element(text: &str) -> Element<'static, u8> {
        element_of(Span::new(text.to_owned()))
    }

    fn element_of(span: Span<'static, u8>) -> Element<'static, u8> {
        selectable_rich(
            vec![span],
            Vec::new(),
            Params {
                size: None,
                font: None,
                wrapping: Wrapping::WordOrGlyph,
                muted: false,
            },
            |link: u8| link,
            Some(ESCAPED),
        )
    }

    /// What the test widgets publish when they use an Esc.
    const ESCAPED: u8 = 200;

    #[test]
    fn layout_is_exactly_the_childs() {
        let renderer = renderer();
        let text = "one two three\nfour five six seven eight nine ten";
        for width in [60.0, 200.0, 800.0] {
            let limits = layout::Limits::new(Size::ZERO, Size::new(width, 4000.0));
            let mut wrapped = element(text);
            let mut tree = Tree::new(wrapped.as_widget());
            let got = wrapped
                .as_widget_mut()
                .layout(&mut tree, &renderer, &limits);
            let mut bare: Element<'static, u8> =
                rich_text(vec![Span::new(text.to_owned()).link(1u8)])
                    .on_link_click(|link: u8| link)
                    .wrapping(Wrapping::WordOrGlyph)
                    .width(Length::Fill)
                    .into();
            let mut tree = Tree::new(bare.as_widget());
            let want = bare.as_widget_mut().layout(&mut tree, &renderer, &limits);
            assert_eq!(got.size(), want.size(), "width {width}");
        }
    }

    /// Sends `events` to a laid-out selectable and returns what it wrote to
    /// the clipboard.
    fn drive(text: &str, events: &[Event], cursors: &[Point]) -> Vec<(clipboard::Kind, String)> {
        drive_with(element(text), events, cursors)
    }

    fn drive_with(
        mut ui: Element<'static, u8>,
        events: &[Event],
        cursors: &[Point],
    ) -> Vec<(clipboard::Kind, String)> {
        let renderer = renderer();
        let mut tree = Tree::new(ui.as_widget());
        let limits = layout::Limits::new(Size::ZERO, Size::new(400.0, 4000.0));
        let node = ui.as_widget_mut().layout(&mut tree, &renderer, &limits);
        let layout = Layout::new(&node);
        let mut clipboard = Recorder::default();
        let mut messages = Vec::new();
        for (event, at) in events.iter().zip(cursors) {
            let mut shell = Shell::new(&mut messages);
            ui.as_widget_mut().update(
                &mut tree,
                event,
                layout,
                mouse::Cursor::Available(*at),
                &renderer,
                &mut clipboard,
                &mut shell,
                &Rectangle::new(Point::ORIGIN, Size::new(400.0, 4000.0)),
            );
        }
        clipboard.0
    }

    fn press() -> Event {
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
    }
    fn release() -> Event {
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
    }
    fn moved(at: Point) -> Event {
        Event::Mouse(mouse::Event::CursorMoved { position: at })
    }
    fn key(modifiers: Modifiers) -> Event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Character("c".into()),
            modified_key: Key::Character("c".into()),
            physical_key: Physical::Code(iced::keyboard::key::Code::KeyC),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    }

    #[test]
    fn the_clipboard_is_written_only_for_a_selection() {
        let start = Point::new(1.0, 5.0);
        let end = Point::new(300.0, 5.0);
        // Ctrl+C with nothing selected writes nothing.
        assert!(drive("hello world", &[key(Modifiers::COMMAND)], &[start]).is_empty());
        // A plain click selects nothing and writes nothing.
        assert!(drive("hello world", &[press(), release()], &[start, start]).is_empty());
        // A drag writes the primary selection at its end, Ctrl+C the standard one.
        let wrote = drive(
            "hello world",
            &[
                press(),
                moved(end),
                release(),
                key(Modifiers::COMMAND),
                key(Modifiers::empty()),
            ],
            &[start, end, end, end, end],
        );
        assert_eq!(
            wrote,
            vec![
                (clipboard::Kind::Primary, "hello world".to_owned()),
                (clipboard::Kind::Standard, "hello world".to_owned()),
            ]
        );
    }

    #[test]
    fn a_drag_that_starts_on_a_link_selects_nothing() {
        let start = Point::new(1.0, 5.0);
        let end = Point::new(300.0, 5.0);
        let link = element_of(Span::new("hello world".to_owned()).link(1u8));
        let wrote = drive_with(link, &[press(), moved(end), release()], &[start, end, end]);
        assert!(wrote.is_empty());
    }

    #[test]
    fn a_double_click_selects_a_word() {
        let at = Point::new(2.0, 5.0);
        let wrote = drive(
            "hello world",
            &[press(), release(), press(), release()],
            &[at; 4],
        );
        assert_eq!(wrote, vec![(clipboard::Kind::Primary, "hello".to_owned())]);
    }

    #[test]
    fn the_menu_has_copy_and_select_all_and_copy_needs_a_selection() {
        assert_eq!(ENTRIES, [Entry::Copy, Entry::SelectAll]);
        assert_eq!(Entry::Copy.label(), "Copy");
        assert_eq!(Entry::SelectAll.label(), "Select all");
        assert!(!Entry::Copy.enabled(false));
        assert!(Entry::Copy.enabled(true));
        assert!(Entry::SelectAll.enabled(false));
        assert!(Entry::SelectAll.enabled(true));
    }

    #[test]
    fn the_menu_position_stays_inside_the_window() {
        let size = Size::new(100.0, 60.0);
        let window = Size::new(400.0, 300.0);
        let at = |x, y| menu_position(Point::new(x, y), size, window);
        assert_eq!(at(10.0, 20.0), Point::new(10.0, 20.0));
        assert_eq!(at(390.0, 20.0), Point::new(300.0, 20.0));
        assert_eq!(at(10.0, 290.0), Point::new(10.0, 240.0));
        assert_eq!(at(-5.0, -5.0), Point::new(0.0, 0.0));
        // A window smaller than the menu pins it to the top left corner.
        assert_eq!(
            menu_position(Point::new(50.0, 50.0), size, Size::new(80.0, 40.0)),
            Point::new(0.0, 0.0)
        );
    }

    #[test]
    fn a_point_maps_to_the_row_under_it() {
        let size = menu_size();
        assert!(size.width > 0.0 && size.height > 0.0);
        let menu = Rectangle::new(Point::new(50.0, 80.0), size);
        let center = |i| row_bounds(menu, i).center();
        assert_eq!(entry_at(menu, center(0)), Some(Entry::Copy));
        assert_eq!(entry_at(menu, center(1)), Some(Entry::SelectAll));
        assert_eq!(entry_at(menu, Point::new(0.0, 0.0)), None);
        assert_eq!(
            entry_at(menu, Point::new(menu.x + 1.0, menu.y + size.height + 1.0)),
            None
        );
    }

    /// The widget with its tree, driven like the runtime does: the menu
    /// overlay sees an event first, then the widget.
    struct Rig {
        ui: Element<'static, u8>,
        tree: Tree,
        node: layout::Node,
        renderer: iced::Renderer,
        clipboard: Recorder,
        /// What the widget and its overlay published.
        messages: Vec<u8>,
    }

    const WINDOW: Size = Size::new(400.0, 300.0);

    impl Rig {
        fn new(text: &str) -> Self {
            let renderer = renderer();
            let mut ui = element(text);
            let mut tree = Tree::new(ui.as_widget());
            let limits = layout::Limits::new(Size::ZERO, Size::new(400.0, 4000.0));
            let node = ui.as_widget_mut().layout(&mut tree, &renderer, &limits);
            Self {
                ui,
                tree,
                node,
                renderer,
                clipboard: Recorder::default(),
                messages: Vec::new(),
            }
        }

        /// The open menu's bounds.
        fn menu(&mut self) -> Option<Rectangle> {
            let viewport = Rectangle::new(Point::ORIGIN, WINDOW);
            let mut overlay = self.ui.as_widget_mut().overlay(
                &mut self.tree,
                Layout::new(&self.node),
                &self.renderer,
                &viewport,
                Vector::ZERO,
            )?;
            let node = overlay.as_overlay_mut().layout(&self.renderer, WINDOW);
            Some(Layout::new(&node).bounds())
        }

        /// Sends `event` with the cursor at `at`; whether it was captured.
        fn send(&mut self, event: Event, at: Point) -> bool {
            let viewport = Rectangle::new(Point::ORIGIN, WINDOW);
            let cursor = mouse::Cursor::Available(at);
            let mut messages = Vec::new();
            let captured = self.send_collecting(&event, cursor, viewport, &mut messages);
            self.messages.extend(messages);
            captured
        }

        fn send_collecting(
            &mut self,
            event: &Event,
            cursor: mouse::Cursor,
            viewport: Rectangle,
            messages: &mut Vec<u8>,
        ) -> bool {
            let mut shell = Shell::new(messages);
            if let Some(mut overlay) = self.ui.as_widget_mut().overlay(
                &mut self.tree,
                Layout::new(&self.node),
                &self.renderer,
                &viewport,
                Vector::ZERO,
            ) {
                let node = overlay.as_overlay_mut().layout(&self.renderer, WINDOW);
                overlay.as_overlay_mut().update(
                    event,
                    Layout::new(&node),
                    cursor,
                    &self.renderer,
                    &mut self.clipboard,
                    &mut shell,
                );
                if shell.is_event_captured() {
                    return true;
                }
            }
            self.ui.as_widget_mut().update(
                &mut self.tree,
                event,
                Layout::new(&self.node),
                cursor,
                &self.renderer,
                &mut self.clipboard,
                &mut shell,
                &viewport,
            );
            shell.is_event_captured()
        }

        fn drag_all(&mut self) {
            let (a, b) = (Point::new(1.0, 5.0), Point::new(300.0, 5.0));
            self.send(press(), a);
            self.send(moved(b), b);
            self.send(release(), b);
        }

        fn right_press(&mut self, at: Point) {
            self.send(
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
                at,
            );
        }

        fn click_row(&mut self, index: usize) {
            let menu = self.menu().expect("the menu is open");
            let at = row_bounds(menu, index).center();
            self.send(press(), at);
        }
    }

    impl Rig {
        /// The widget drawn on a white background, as RGBA bytes.
        fn pixels(&mut self) -> Vec<u8> {
            use iced::advanced::Renderer as _;
            use iced::advanced::renderer::Headless as _;
            self.renderer.reset(Rectangle::new(Point::ORIGIN, WINDOW));
            let theme = crate::theme::built_in();
            // A message row under the pointer has the hover background.
            self.renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle::new(Point::ORIGIN, WINDOW),
                    ..renderer::Quad::default()
                },
                crate::theme::semantic(&theme).message_hover,
            );
            self.ui.as_widget().draw(
                &self.tree,
                &mut self.renderer,
                &theme,
                &renderer::Style {
                    text_color: iced::Color::BLACK,
                },
                Layout::new(&self.node),
                mouse::Cursor::Unavailable,
                &Rectangle::new(Point::ORIGIN, WINDOW),
            );
            self.renderer.screenshot(
                Size::new(WINDOW.width as u32, WINDOW.height as u32),
                1.0,
                iced::Color::WHITE,
            )
        }
    }

    /// The colour of the pixel at (`x`, `y`) of `rgba`, a `WINDOW`-wide image.
    fn pixel(rgba: &[u8], x: usize, y: usize) -> iced::Color {
        let at = (y * WINDOW.width as usize + x) * 4;
        iced::Color::from_rgb8(rgba[at], rgba[at + 1], rgba[at + 2])
    }

    #[test]
    fn a_selection_is_visible_on_the_hovered_row() {
        let mut rig = Rig::new("hello world");
        let before = rig.pixels();
        rig.drag_all();
        let after = rig.pixels();
        // Inside the selected line, above the letters.
        let (was, now) = (pixel(&before, 2, 2), pixel(&after, 2, 2));
        let seen = crate::theme::delta_e76(was, now);
        assert!(
            seen >= 25.0,
            "the highlight differs by only {seen} {was:?} {now:?}"
        );
    }

    fn escape() -> Event {
        escape_with(Modifiers::empty(), false)
    }

    fn escape_with(modifiers: Modifiers, repeat: bool) -> Event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            physical_key: Physical::Code(iced::keyboard::key::Code::Escape),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat,
        })
    }

    #[test]
    fn a_right_press_opens_the_menu_at_the_press_point() {
        let mut rig = Rig::new("hello world");
        assert!(rig.menu().is_none());
        rig.right_press(Point::new(20.0, 8.0));
        let menu = rig.menu().expect("the menu is open");
        assert_eq!(menu.position(), Point::new(20.0, 8.0));
    }

    #[test]
    fn the_menu_is_kept_inside_the_window() {
        let mut rig = Rig::new("hello world");
        rig.right_press(Point::new(399.0, 5.0));
        let menu = rig.menu().expect("the menu is open");
        assert!(menu.x + menu.width <= WINDOW.width);
    }

    #[test]
    fn copy_writes_the_selection_and_closes_the_menu() {
        let mut rig = Rig::new("hello world");
        rig.drag_all();
        rig.clipboard.0.clear();
        rig.right_press(Point::new(20.0, 8.0));
        rig.click_row(0);
        assert_eq!(
            rig.clipboard.0,
            vec![(clipboard::Kind::Standard, "hello world".to_owned())]
        );
        assert!(rig.menu().is_none());
    }

    #[test]
    fn copy_is_disabled_without_a_selection() {
        let mut rig = Rig::new("hello world");
        rig.right_press(Point::new(20.0, 8.0));
        rig.click_row(0);
        assert!(rig.clipboard.0.is_empty());
        assert!(rig.menu().is_some());
    }

    #[test]
    fn select_all_selects_the_block_and_closes_the_menu() {
        let mut rig = Rig::new("hello world");
        rig.right_press(Point::new(20.0, 8.0));
        rig.click_row(1);
        assert!(rig.menu().is_none());
        assert_eq!(
            rig.clipboard.0,
            vec![(clipboard::Kind::Primary, "hello world".to_owned())]
        );
        rig.send(key(Modifiers::COMMAND), Point::new(1.0, 5.0));
        assert_eq!(
            rig.clipboard.0.last(),
            Some(&(clipboard::Kind::Standard, "hello world".to_owned()))
        );
    }

    #[test]
    fn escape_and_an_outside_left_press_close_the_menu() {
        let mut rig = Rig::new("hello world");
        rig.right_press(Point::new(20.0, 8.0));
        assert!(rig.send(escape(), Point::new(20.0, 8.0)));
        assert!(rig.menu().is_none());
        rig.right_press(Point::new(20.0, 8.0));
        assert!(rig.send(press(), Point::new(350.0, 250.0)));
        assert!(rig.menu().is_none());
        // A press inside the menu is used up by it.
        rig.right_press(Point::new(20.0, 8.0));
        let menu = rig.menu().expect("open");
        assert!(rig.send(press(), row_bounds(menu, 0).center()));
        assert!(rig.menu().is_some());
    }

    // ---- the selection rectangles ----

    fn built() -> usize {
        BUILT.with(std::cell::Cell::get)
    }

    /// A block with a link, a pill, an empty line and a wrapped line.
    fn mixed_block() -> (Vec<Span<'static, u8>>, Vec<bool>) {
        let pill = format!("{PILL_MARGIN}@bob{PILL_MARGIN}");
        let spans = vec![
            Span::new("first line with a ".to_owned()),
            Span::new("link".to_owned()).link(1u8),
            Span::new(" and ".to_owned()),
            Span::new(pill),
            Span::new(
                "\n\nthird line is long enough that it wraps around the narrow test width\nlast"
                    .to_owned(),
            ),
        ];
        (spans, vec![false, false, false, true, false])
    }

    fn selectable_of(
        spans: Vec<Span<'static, u8>>,
        pills: Vec<bool>,
    ) -> Selectable<'static, u8, u8> {
        let spans: Rc<[Span<'static, u8>]> = spans.into();
        Selectable {
            child: rich_text(Rc::clone(&spans))
                .on_link_click(|link: u8| link)
                .into(),
            spans,
            pills,
            params: Params {
                size: None,
                font: None,
                wrapping: Wrapping::WordOrGlyph,
                muted: false,
            },
            on_escape: None,
        }
    }

    /// The first algorithm: split every touched line and lay it out again.
    fn old_quads(
        block: &Selectable<'static, u8, u8>,
        renderer: &iced::Renderer,
        shadow: &Shadow,
        range: &Range<usize>,
    ) -> Vec<Rectangle> {
        let mut out = Vec::new();
        let lines = split_lines(&block.spans);
        for (line, spans) in shadow.lines.iter().zip(&lines) {
            let lo = range.start.max(line.range.start);
            let hi = range.end.min(line.range.end);
            if lo >= hi {
                continue;
            }
            let parts = split_for_selection(spans, lo - line.range.start..hi - line.range.start);
            let spans: Vec<_> = parts.iter().map(|(span, _)| span.clone()).collect();
            let paragraph = block.paragraph(renderer, &spans, shadow.width);
            for (i, (_, on)) in parts.iter().enumerate() {
                if !on {
                    continue;
                }
                out.extend(paragraph.span_bounds(i).into_iter().map(|rect| Rectangle {
                    y: rect.y + line.top,
                    ..rect
                }));
            }
        }
        out
    }

    #[test]
    fn whole_lines_take_their_rectangles_from_the_shadow() {
        let renderer = renderer();
        let (spans, pills) = mixed_block();
        let block = selectable_of(spans, pills);
        let model = Model::of_spans(&block.spans, &block.pills);
        let shadow = block.build_shadow(&renderer, &model, 150.0);
        let len = model.text().len();
        let first_end = shadow.lines[0].range.end;
        let last_start = shadow.lines[shadow.lines.len() - 1].range.start;
        for range in [
            0..len,
            3..len - 2,
            5..first_end,
            first_end - 4..last_start + 2,
            last_start..len,
        ] {
            let got = block.quads_for(&renderer, &shadow, &range);
            let want = old_quads(&block, &renderer, &shadow, &range);
            assert!(!want.is_empty(), "{range:?}");
            assert_eq!(got, want, "{range:?}");
        }
    }

    #[test]
    fn a_drag_over_a_long_block_lays_out_only_its_edge_lines() {
        let text = (0..60)
            .map(|i| format!("line number {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut rig = Rig::new(&text);
        rig.send(press(), Point::new(1.0, 5.0));
        let mut most = 0;
        let mut moves = 0;
        for i in 1..60 {
            let at = Point::new(30.0, 3.0 + 20.0 * i as f32);
            let before = built();
            rig.send(moved(at), at);
            most = most.max(built() - before);
            moves += 1;
        }
        assert_eq!(moves, 59);
        assert!(most <= 2, "a CursorMoved built {most} paragraphs");
        assert!(!rig.ui.as_widget().children().is_empty());
        let state = rig.tree.state.downcast_ref::<State>();
        assert!(state.quads.len() >= 50, "{} quads", state.quads.len());
    }

    fn holds_nothing(rig: &Rig) -> bool {
        let state = rig.tree.state.downcast_ref::<State>();
        state.model.is_none() && state.shadow.is_none()
    }

    #[test]
    fn a_cleared_selection_keeps_no_model_or_shadow() {
        let outside = Point::new(350.0, 250.0);
        let mut rig = Rig::new("hello world");
        assert!(holds_nothing(&rig));
        rig.drag_all();
        assert!(!holds_nothing(&rig));
        // A press outside clears it.
        rig.send(press(), outside);
        assert!(holds_nothing(&rig));
        // A new press in the same block still selects and copies.
        // (Another start point, so it is not a double click.)
        rig.clipboard.0.clear();
        let (a, b) = (Point::new(40.0, 5.0), Point::new(300.0, 5.0));
        rig.send(press(), a);
        rig.send(moved(b), b);
        rig.send(release(), b);
        rig.send(key(Modifiers::COMMAND), a);
        let (_, copied) = rig.clipboard.0.last().expect("copied").clone();
        assert!(
            !copied.is_empty() && "hello world".ends_with(&copied),
            "{copied:?}"
        );
        // So does Esc.
        assert!(rig.send(escape(), Point::new(1.0, 5.0)));
        assert!(holds_nothing(&rig));
    }

    #[test]
    fn escape_is_published_exactly_when_it_is_used() {
        let at = Point::new(1.0, 5.0);
        // Neither a selection nor a menu: not captured, nothing published.
        let mut rig = Rig::new("hello world");
        assert!(!rig.send(escape(), at));
        assert!(rig.messages.is_empty());
        // A selection: cleared, captured, one message.
        rig.drag_all();
        assert!(rig.send(escape(), at));
        assert_eq!(rig.messages, vec![ESCAPED]);
        // Cleared, so the next Esc is not ours.
        assert!(!rig.send(escape(), at));
        assert_eq!(rig.messages, vec![ESCAPED]);
        // An open menu: closed, captured, one more message.
        rig.right_press(Point::new(20.0, 8.0));
        assert!(rig.send(escape(), at));
        assert!(rig.menu().is_none());
        assert_eq!(rig.messages, vec![ESCAPED, ESCAPED]);
        assert!(holds_nothing(&rig));
    }

    #[test]
    fn an_esc_that_no_shortcut_follows_is_not_used() {
        let at = Point::new(1.0, 5.0);
        for event in [
            escape_with(Modifiers::CTRL, false),
            escape_with(Modifiers::SHIFT, false),
            escape_with(Modifiers::empty(), true),
        ] {
            let mut rig = Rig::new("hello world");
            rig.drag_all();
            assert!(!rig.send(event.clone(), at));
            assert!(rig.messages.is_empty());
            // The selection is still there for the next plain Esc.
            assert!(rig.send(escape(), at));
            assert_eq!(rig.messages, vec![ESCAPED]);

            let mut rig = Rig::new("hello world");
            rig.right_press(Point::new(20.0, 8.0));
            assert!(!rig.send(event, at));
            assert!(rig.menu().is_some());
            assert!(rig.messages.is_empty());
        }
    }

    #[test]
    fn closing_the_menu_keeps_what_a_selection_needs() {
        let mut rig = Rig::new("hello world");
        rig.drag_all();
        rig.right_press(Point::new(20.0, 8.0));
        rig.send(press(), Point::new(350.0, 250.0));
        assert!(rig.menu().is_none());
        // The press outside the menu was used up; the selection stays.
        rig.send(key(Modifiers::COMMAND), Point::new(1.0, 5.0));
        assert_eq!(
            rig.clipboard.0.last(),
            Some(&(clipboard::Kind::Standard, "hello world".to_owned()))
        );
    }
}

//! The spaces rail: **Home**, then the top-level spaces and folders in the
//! user's order.
//!
//! An item has no button inside, which would swallow the press: a click is a
//! press and a release on the same item, and the drag belongs to a sweeten
//! column (see `rail_reorder.rs`).

use std::time::Duration;

use iced::widget::text::Wrapping;
use iced::widget::{
    Column, Stack, button, column, container, image, mouse_area, row, scrollable, space, text,
    tooltip,
};
use iced::{Background, Color, Element, Padding, border, mouse};
use sweeten::widget::column::Style as DragStyle;
use twicecat_core::api::{RoomId, SpaceView, UnreadCountsView};

use crate::avatars::{AvatarState, Avatars, NEUTRAL_INITIALS, initials, placeholder_color};
use crate::rail_reorder::RailColumn;
use crate::sidebar::SidebarState;
use crate::sidebar_menu::SidebarMenuMessage;
use crate::spaces::{RailFolder, RailItem, RailKey, SpacesMessage};
use crate::state::{App, Message};
use crate::text_safety::{MAX_NAME_CHARS, name_or_placeholder};
use crate::theme;
use crate::ui::focus_stop::focus_stop;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::press_spy::press_spy;
use crate::ui::tokens;

pub const RAIL_COLLAPSED_WIDTH: f32 = 72.0;

pub const RAIL_EXPANDED_WIDTH: f32 = 200.0;

/// The zone that holds the icon in the expanded rail; the name takes the rest.
const ICON_ZONE: f32 = 60.0;

const LABEL_PAD: f32 = 8.0;

const LABEL_WIDTH: f32 = RAIL_EXPANDED_WIDTH - ICON_ZONE - LABEL_PAD;

pub fn rail_width(expanded: bool) -> f32 {
    if expanded {
        RAIL_EXPANDED_WIDTH
    } else {
        RAIL_COLLAPSED_WIDTH
    }
}

/// The text has no ellipsis of its own, so the name is cut by count: an average
/// glyph is about 0.6 of the text size wide.
fn label_budget() -> usize {
    (LABEL_WIDTH / (tokens::BODY * 0.6)) as usize
}

/// The name as the expanded rail draws it: cleaned by [`name_or_placeholder`]
/// and cut to `label_budget`.
pub fn rail_label(name: &str) -> String {
    name_or_placeholder(name, label_budget())
}

const SLOT_HEIGHT: f32 = 48.0;

const ICON: f32 = 44.0;

/// The pill at the slot's left edge.
const PILL_WIDTH: f32 = 4.0;

/// Height and smallest width of the badge.
const BADGE: f32 = 18.0;

const BADGE_OUTLINE: f32 = 2.0;

const RING: f32 = 2.0;

const NESTED_INDENT: f32 = 4.0;

const SEPARATOR: (f32, f32) = (32.0, 2.0);

/// The least alpha of the separator's text colour.
const SEPARATOR_ALPHA_MIN: f32 = 0.20;

/// WCAG non-text contrast. [`SEPARATOR_ALPHA_MIN`] is far below it in every
/// theme, so the alpha is raised until it holds.
const SEPARATOR_CONTRAST: f32 = 3.0;

const SUB_SLOT_HEIGHT: f32 = 40.0;
const SUB_ICON: f32 = 32.0;

const SUB_INDENT: f32 = 8.0;

/// The glyph; [`CHEVRON_MARK`] is the round mark around it, which is the click
/// target.
const CHEVRON: f32 = 12.0;
const CHEVRON_MARK: f32 = 16.0;

const MINI: f32 = 18.0;

/// How far the pointer must move, in pixels, before a rail item is picked up.
/// sweeten picks on "more than" this, so a click may wobble by 4 px.
const DEADBAND: f32 = 4.0;

const DRAG_SCALE: f32 = 1.05;

pub const TOOLTIP_DELAY: Duration = Duration::from_millis(500);

/// The strongest of selected, hover and unread wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemState {
    /// A circle, no pill.
    Default,
    /// A short pill.
    Unread,
    /// A squircle and a longer pill.
    Hover,
    /// A squircle, the longest pill and a ring.
    Selected,
}

impl ItemState {
    /// Selected wins over hover, and hover over unread.
    pub fn of(selected: bool, hover: bool, unread: bool) -> Self {
        if selected {
            Self::Selected
        } else if hover {
            Self::Hover
        } else if unread {
            Self::Unread
        } else {
            Self::Default
        }
    }
}

pub fn pill_height(state: ItemState) -> f32 {
    match state {
        ItemState::Default => 0.0,
        ItemState::Unread => 8.0,
        ItemState::Hover => 20.0,
        ItemState::Selected => 32.0,
    }
}

/// A circle idle, a squircle when hovered or selected.
pub fn icon_radius(state: ItemState) -> f32 {
    match state {
        ItemState::Default | ItemState::Unread => ICON / 2.0,
        ItemState::Hover | ItemState::Selected => 14.0,
    }
}

/// Whether the counts call for the pill.
pub fn is_unread(counts: &UnreadCountsView) -> bool {
    counts.unread || counts.notifications > 0 || counts.highlights > 0
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RailBadge {
    pub text: String,
    pub mention: bool,
}

/// Mentions when there are any, else notifications. Unread alone gets no badge:
/// the pill says it.
pub fn badge_text(counts: &UnreadCountsView) -> Option<RailBadge> {
    let (count, mention) = if counts.highlights > 0 {
        (counts.highlights, true)
    } else if counts.notifications > 0 {
        (counts.notifications, false)
    } else {
        return None;
    };
    Some(RailBadge {
        text: kit::badge_text(count),
        mention,
    })
}

pub fn home_counts(app: &App) -> UnreadCountsView {
    app.spaces.outside()
}

pub fn view(app: &App) -> Element<'_, Message> {
    if app.spaces.is_empty() {
        return space().width(0).into();
    }
    let wide = app.rail_expanded();
    let full = rail_width(wide);
    let selected = app.query.space.as_ref();
    let hover = app.rail_hover.as_ref();
    let home = home_counts(app);
    // Home is outside the reorderable column: it cannot be picked up, and
    // nothing can be dropped before it.
    let items: Column<'_, Message> = column![
        slot(Slot {
            kind: Kind::Item,
            chevron: None,
            cue: cue(app, &RailKey::Home),
            key: RailKey::Home,
            icon: round(Icon::Home.glyph().to_owned(), None, ICON / 2.0),
            state: ItemState::of(
                selected.is_none(),
                hover == Some(&RailKey::Home),
                is_unread(&home),
            ),
            counts: home,
            name: "Home".to_owned(),
            width: full,
            wide,
        }),
        separator(wide),
        rail_column(app, wide),
    ]
    .spacing(4)
    .padding([6, 0]);
    // The control is under the scrolling items, so it is always in view and is
    // the last Tab stop of the rail.
    let rail = column![
        scrollable(items).height(iced::Fill),
        collapse_control(wide, app.rail_covered())
    ];
    row![
        container(rail)
            .width(full)
            .height(iced::Fill)
            .style(kit::sidebar_style),
        kit::vertical_divider(),
    ]
    .height(iced::Fill)
    .into()
}

pub const COLLAPSE_STOP_ID: &str = "spaces-rail-collapse";

pub const COLLAPSE_WORDS: &str = "Collapse";

pub const EXPAND_WORDS: &str = "Expand spaces";

/// The control at the bottom of the rail that switches it between wide and
/// narrow. It is a Tab stop, except while a layer covers the rail.
fn collapse_control<'a>(wide: bool, covered: bool) -> Element<'a, Message> {
    let press = Message::Spaces(SpacesMessage::ToggleRail);
    let control: Element<'a, Message> = if wide {
        button(
            row![
                icons::icon(Icon::ChevronLeft),
                text(COLLAPSE_WORDS).wrapping(Wrapping::None)
            ]
            .spacing(tokens::S)
            .align_y(iced::Center),
        )
        .padding([tokens::S, tokens::M])
        .width(iced::Fill)
        .on_press(press.clone())
        .style(kit::ghost_style)
        .into()
    } else {
        kit::tip(
            button(icons::icon(Icon::ChevronRight))
                .padding(tokens::S)
                .width(iced::Fill)
                .on_press(press.clone())
                .style(kit::icon_style),
            EXPAND_WORDS,
        )
    };
    // Under a layer the control is a plain button: a focus it held is dropped
    // with its stop, so no key reaches it from behind a dialog.
    let control = if covered {
        control
    } else {
        focus_stop(control, COLLAPSE_STOP_ID, press)
    };
    container(control)
        .width(iced::Fill)
        .padding(tokens::S)
        .into()
}

/// The line under **Home**, outside the column that reorders.
fn separator<'a>(wide: bool) -> Element<'a, Message> {
    let zone = if wide {
        ICON_ZONE
    } else {
        RAIL_COLLAPSED_WIDTH
    };
    container(
        container(space().width(SEPARATOR.0).height(SEPARATOR.1)).style(|t: &iced::Theme| {
            container::Style {
                background: Some(Background::Color(separator_color(t))),
                border: border::rounded(SEPARATOR.1 / 2.0),
                ..container::Style::default()
            }
        }),
    )
    .width(zone)
    .center_x(zone)
    .into()
}

fn wash(top: Color, base: Color, alpha: f32) -> Color {
    Color::from_rgb(
        base.r + (top.r - base.r) * alpha,
        base.g + (top.g - base.g) * alpha,
        base.b + (top.b - base.b) * alpha,
    )
}

/// [`SEPARATOR_ALPHA_MIN`], or the least more that gives [`SEPARATOR_CONTRAST`]
/// against the rail.
fn separator_alpha(t: &iced::Theme) -> f32 {
    let text = t.palette().text;
    let rail = theme::semantic(t).sidebar;
    let mut percent: u8 = 20;
    // `SEPARATOR_ALPHA_MIN` as a whole percent, then 5 % at a time.
    debug_assert!((SEPARATOR_ALPHA_MIN * 100.0 - f32::from(percent)).abs() < 0.01);
    while percent < 100
        && theme::contrast(wash(text, rail, f32::from(percent) / 100.0), rail) < SEPARATOR_CONTRAST
    {
        percent += 5;
    }
    f32::from(percent) / 100.0
}

fn separator_color(t: &iced::Theme) -> Color {
    Color {
        a: separator_alpha(t),
        ..t.palette().text
    }
}

/// Whether the layout can be changed, so that the rail can be dragged.
fn customizable(app: &App) -> bool {
    matches!(
        app.sidebar.state(),
        SidebarState::Loaded | SidebarState::Full
    )
}

/// The top-level items in one sweeten column. sweeten has no cancel, so after a
/// cancelled drag (`rail_generation` is odd) the column is wrapped in one more
/// widget: iced then drops sweeten's state and the drag with it. A `container`
/// would not do, it forwards its content's tag.
fn rail_column(app: &App, wide: bool) -> Element<'_, Message> {
    let full = rail_width(wide);
    let mut items = sweeten::widget::Column::new()
        .spacing(4)
        .deadband_zone(DEADBAND)
        .style(drag_style);
    for item in app.spaces.rail_items(app.sidebar.layout()) {
        items = match item {
            RailItem::Space(space) => items.push(space_item(app, space, full, false, wide)),
            RailItem::Folder(folder) => items.push(folder_view(app, &folder, wide)),
        };
    }
    if customizable(app) {
        items = items.on_drag(|event| {
            Message::Spaces(SpacesMessage::RailReorder(RailColumn::Top, event.into()))
        });
    }
    let items: Element<'_, Message> = items.into();
    if app.rail_generation % 2 == 1 {
        column![items].into()
    } else {
        items
    }
}

/// The focus colour marks where the dragged item came from, the selection wash
/// what slides aside.
fn drag_style(t: &iced::Theme) -> DragStyle {
    let sem = theme::semantic(t);
    DragStyle {
        scale: DRAG_SCALE,
        moved_item_overlay: sem.selection,
        ghost_border: border::rounded(tokens::LARGE).color(sem.focus).width(RING),
        ghost_background: Background::Color(sem.selection),
    }
}

/// One line, capped, with a placeholder when blank.
pub fn space_name(space: &SpaceView) -> String {
    name_or_placeholder(&space.name, MAX_NAME_CHARS)
}

/// The folder's name, or "Folder".
fn folder_name(folder: &RailFolder<'_>) -> String {
    match folder.name {
        Some(name) => name_or_placeholder(name, MAX_NAME_CHARS),
        None => "Folder".to_owned(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Cue {
    /// `Grab` for what can be dragged, `Grabbing` during a drag, `Pointer`
    /// otherwise.
    cursor: mouse::Interaction,
}

fn cue(app: &App, key: &RailKey) -> Cue {
    let cursor = if app.rail_reorder.is_some() {
        mouse::Interaction::Grabbing
    } else if *key != RailKey::Home && customizable(app) {
        mouse::Interaction::Grab
    } else {
        mouse::Interaction::Pointer
    };
    Cue { cursor }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A top-level item. It reports the press without taking it, so the column
    /// that reorders can pick it; a click is its release.
    Item,
    /// A sub-space under its space. It takes the press (a click is the press),
    /// so nothing is picked from it.
    Sub,
}

impl Kind {
    fn icon(self) -> f32 {
        match self {
            Self::Item => ICON,
            Self::Sub => SUB_ICON,
        }
    }

    fn height(self) -> f32 {
        match self {
            Self::Item => SLOT_HEIGHT,
            Self::Sub => SUB_SLOT_HEIGHT,
        }
    }
}

struct Chevron {
    space: RoomId,
    open: bool,
    hover: bool,
}

struct Slot<'a> {
    kind: Kind,
    cue: Cue,
    key: RailKey,
    icon: Element<'a, Message>,
    state: ItemState,
    counts: UnreadCountsView,
    name: String,
    width: f32,
    wide: bool,
    chevron: Option<Chevron>,
}

/// A top-level space, or one inside an open folder (`nested`), with the band of
/// its sub-spaces when its tree is open. Both are one item of the column that
/// reorders, so they move together.
fn space_item<'a>(
    app: &'a App,
    parent: &'a SpaceView,
    width: f32,
    nested: bool,
    wide: bool,
) -> Element<'a, Message> {
    let subs = app.spaces.sub_spaces(&parent.id);
    if subs.is_empty() {
        return space_slot(app, parent, width, None, wide);
    }
    let open = app.rail_expanded.contains(&parent.id);
    let head = space_slot(app, parent, width, Some(open), wide);
    if !open {
        return head;
    }
    let slots = subs
        .into_iter()
        .map(|sub| sub_slot(app, sub, width - SUB_INDENT, wide));
    let band = container(row![
        space().width(SUB_INDENT),
        Column::with_children(slots).spacing(2)
    ])
    .width(width)
    .padding([4, 0])
    .style(move |t: &iced::Theme| tree_band_style(t, nested));
    // An expanded space takes the press, so it is not dragged: sweeten picks
    // the item whose centre is nearest, and a tall item's centre is far from
    // its head, so a neighbour could be lifted.
    mouse_area(column![head, band].spacing(4))
        .on_press(Message::Spaces(SpacesMessage::RailPressed(RailKey::Space(
            parent.id.clone(),
        ))))
        .into()
}

/// `tree` is `None` when the space has no sub-spaces, else whether its tree is
/// open. A closed parent stands for the selected sub-space, as a closed folder
/// does for its space.
pub fn space_state(app: &App, space: &SpaceView, tree: Option<bool>) -> ItemState {
    let key = RailKey::Space(space.id.clone());
    let selected = app.query.space.as_ref() == Some(&space.id)
        || (tree == Some(false)
            && app
                .spaces
                .holds_selected(&space.id, app.query.space.as_ref()));
    ItemState::of(
        selected,
        app.rail_hover.as_ref() == Some(&key),
        is_unread(&app.spaces.unread_for(&space.id)),
    )
}

/// `tree` as in [`space_state`].
fn space_slot<'a>(
    app: &'a App,
    space: &'a SpaceView,
    width: f32,
    tree: Option<bool>,
    wide: bool,
) -> Element<'a, Message> {
    let key = RailKey::Space(space.id.clone());
    let counts = app.spaces.unread_for(&space.id);
    let hover = app.rail_hover.as_ref() == Some(&key);
    let state = space_state(app, space, tree);
    let mut cue = cue(app, &key);
    if tree == Some(true) && app.rail_reorder.is_none() {
        // An expanded space cannot be picked up (see `space_item`).
        cue.cursor = mouse::Interaction::Pointer;
    }
    slot(Slot {
        kind: Kind::Item,
        cue,
        key,
        icon: space_icon(space, ICON, icon_radius(state), &app.avatars),
        state,
        counts,
        name: space_name(space),
        width,
        wide,
        chevron: tree.map(|open| Chevron {
            space: space.id.clone(),
            open,
            hover,
        }),
    })
}

/// Selected by a click.
fn sub_slot<'a>(app: &'a App, sub: &'a SpaceView, width: f32, wide: bool) -> Element<'a, Message> {
    let key = RailKey::Space(sub.id.clone());
    let counts = app.spaces.unread_for(&sub.id);
    let state = ItemState::of(
        app.query.space.as_ref() == Some(&sub.id),
        app.rail_hover.as_ref() == Some(&key),
        is_unread(&counts),
    );
    slot(Slot {
        kind: Kind::Sub,
        cue: Cue {
            cursor: mouse::Interaction::Pointer,
        },
        key,
        icon: space_icon(sub, SUB_ICON, sub_icon_radius(state), &app.avatars),
        state,
        counts,
        name: space_name(sub),
        width,
        wide,
        chevron: None,
    })
}

/// [`icon_radius`] for the smaller icon of a sub-space.
fn sub_icon_radius(state: ItemState) -> f32 {
    match state {
        ItemState::Default | ItemState::Unread => SUB_ICON / 2.0,
        ItemState::Hover | ItemState::Selected => 10.0,
    }
}

/// The open folder's tint, one step up inside a folder so that it parts from
/// the folder's own band.
fn tree_band_style(t: &iced::Theme, nested: bool) -> container::Style {
    let sem = theme::semantic(t);
    container::Style {
        background: Some(Background::Color(if nested {
            sem.surface_raised
        } else {
            sem.surface
        })),
        border: border::rounded(tokens::LARGE),
        ..container::Style::default()
    }
}

fn folder_view<'a>(app: &'a App, folder: &RailFolder<'a>, wide: bool) -> Element<'a, Message> {
    let full = rail_width(wide);
    let key = RailKey::Folder(folder.id);
    let counts = app.spaces.folder_counts(folder);
    // A closed folder holding the selected space stands for it.
    let holds_selected = app.query.space.as_ref().is_some_and(|sel| {
        folder
            .spaces
            .iter()
            .any(|space| space.id == *sel || app.spaces.holds_selected(&space.id, Some(sel)))
    });
    let state = ItemState::of(
        !folder.open && holds_selected,
        app.rail_hover.as_ref() == Some(&key),
        is_unread(&counts),
    );
    let head = slot(Slot {
        kind: Kind::Item,
        chevron: None,
        cue: cue(app, &key),
        key,
        icon: folder_icon(folder, icon_radius(state), &app.avatars),
        state,
        counts,
        name: folder_name(folder),
        width: full,
        wide,
    });
    if !folder.open {
        return head;
    }
    // The spaces of an open folder reorder in a column of their own, which
    // takes the press, so the top-level column never picks from here.
    let id = folder.id;
    let mut inside = sweeten::widget::Column::new()
        .spacing(4)
        .deadband_zone(DEADBAND)
        .style(drag_style);
    for space in &folder.spaces {
        inside = inside.push(space_item(app, space, full - NESTED_INDENT, true, wide));
    }
    if customizable(app) {
        inside = inside.on_drag(move |event| {
            Message::Spaces(SpacesMessage::RailReorder(
                RailColumn::Folder(id),
                event.into(),
            ))
        });
    }
    // An open folder is not dragged, for the reason in `space_item`; it moves
    // from its options card.
    mouse_area(
        column![
            head,
            container(row![space().width(NESTED_INDENT), inside])
                .width(full)
                .padding([4, 0])
                .style(band_style),
        ]
        .spacing(4),
    )
    .on_press(Message::Spaces(SpacesMessage::RailPressed(
        RailKey::Folder(id),
    )))
    .into()
}

fn band_style(t: &iced::Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(theme::semantic(t).surface)),
        border: border::rounded(tokens::LARGE),
        ..container::Style::default()
    }
}

/// One item of the rail: the icon, the pill, the badge and, in the wide rail,
/// the name.
fn slot(slot: Slot<'_>) -> Element<'_, Message> {
    let Slot {
        kind,
        cue,
        key,
        icon,
        state,
        counts,
        name,
        width: row_width,
        wide,
        chevron,
    } = slot;
    // The icon's zone: the whole slot in the narrow rail, the left part in the
    // wide one. An indented slot has a narrower zone, so its icon keeps the
    // indent and the names line up.
    let width = if wide {
        ICON_ZONE - (RAIL_EXPANDED_WIDTH - row_width)
    } else {
        row_width
    };
    let (icon_side, height) = (kind.icon(), kind.height());
    let radius = match kind {
        Kind::Item => icon_radius(state),
        Kind::Sub => sub_icon_radius(state),
    };
    let icon = if state == ItemState::Selected {
        iced::widget::stack![icon, ring(icon_side, radius)].into()
    } else {
        icon
    };
    let mut layers: Stack<'_, Message> = Stack::new()
        .width(width)
        .height(height)
        .push(container(icon).center_x(width).center_y(height));
    let pill = pill_height(state);
    if pill > 0.0 {
        layers = layers.push(
            container(container(space().width(PILL_WIDTH).height(pill)).style(pill_style))
                .height(height)
                .center_y(height),
        );
    }
    if let Some(badge) = badge_text(&counts) {
        // The badge sits 4 px beyond the icon's right edge.
        layers = layers.push(
            container(badge_view(badge))
                .align_right(width)
                .align_bottom(height)
                .padding(Padding {
                    right: (width - icon_side) / 2.0 - 4.0,
                    ..Padding::ZERO
                }),
        );
    }
    // The topmost layer, which takes its own press: a click on the chevron
    // neither picks the item up nor selects it.
    if let Some(chevron) = chevron.filter(|c| c.open || c.hover) {
        layers = layers.push(chevron_view(chevron, width, height));
    }
    let content: Element<'_, Message> = if wide {
        let label = container(
            text(rail_label(&name))
                .size(tokens::BODY)
                .wrapping(Wrapping::None),
        )
        .width(LABEL_WIDTH)
        .height(height)
        .center_y(height)
        .clip(true);
        row![layers, label].width(row_width).into()
    } else {
        layers.into()
    };
    let mut area = mouse_area(content)
        .interaction(cue.cursor)
        .on_enter(Message::Spaces(SpacesMessage::Enter(key.clone())))
        .on_exit(Message::Spaces(SpacesMessage::Exit(key.clone())));
    let reported: Element<'_, Message> = match (kind, &key) {
        (Kind::Sub, RailKey::Space(id)) => {
            // This takes the press, so the column that reorders the rail never
            // picks from a sub-space.
            let select = Message::Spaces(SpacesMessage::Select(Some(id.clone())));
            area.on_press(select).into()
        }
        _ => {
            area = area.on_release(Message::Spaces(SpacesMessage::Release(key.clone())));
            let pressed = Message::Spaces(SpacesMessage::RailPressed(key.clone()));
            // Home has no options card.
            if key != RailKey::Home {
                area = area.on_right_press(Message::SidebarMenu(SidebarMenuMessage::Open(key)));
            }
            press_spy(area, pressed)
        }
    };
    tooltip(
        reported,
        container(text(name).size(tokens::CAPTION))
            .padding(tokens::S)
            .style(kit::card_style),
        tooltip::Position::Right,
    )
    .delay(TOOLTIP_DELAY)
    .into()
}

/// Shows or hides the sub-spaces.
fn chevron_view<'a>(chevron: Chevron, width: f32, height: f32) -> Element<'a, Message> {
    let glyph = if chevron.open {
        Icon::SectionOpen
    } else {
        Icon::SectionClosed
    };
    let mark = container(text(glyph.glyph()).size(CHEVRON))
        .width(CHEVRON_MARK)
        .height(CHEVRON_MARK)
        .center_x(CHEVRON_MARK)
        .center_y(CHEVRON_MARK)
        .style(|t: &iced::Theme| container::Style {
            background: Some(Background::Color(theme::semantic(t).sidebar)),
            text_color: Some(t.palette().text),
            border: border::rounded(CHEVRON_MARK / 2.0),
            ..container::Style::default()
        });
    let press = mouse_area(mark)
        .interaction(mouse::Interaction::Pointer)
        .on_press(Message::Spaces(SpacesMessage::ToggleTree(chevron.space)));
    container(press)
        .width(width)
        .height(height)
        .align_x(iced::alignment::Horizontal::Left)
        .align_y(iced::alignment::Vertical::Bottom)
        .padding(Padding {
            left: (width - ICON) / 2.0 - 4.0,
            bottom: 2.0,
            ..Padding::ZERO
        })
        .into()
}

fn pill_style(t: &iced::Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(t.palette().text)),
        border: iced::Border {
            radius: border::right(PILL_WIDTH),
            ..iced::Border::default()
        },
        ..container::Style::default()
    }
}

fn ring<'a>(side: f32, radius: f32) -> Element<'a, Message> {
    container(space())
        .width(side)
        .height(side)
        .style(move |t| container::Style {
            border: border::rounded(radius)
                .color(theme::semantic(t).focus)
                .width(RING),
            ..container::Style::default()
        })
        .into()
}

/// Outlined in the rail's colour, so it parts from the icon.
fn badge_view<'a>(badge: RailBadge) -> Element<'a, Message> {
    let mention = badge.mention;
    let single = badge.text.chars().count() <= 1;
    let label = container(text(badge.text).size(tokens::CAPTION))
        .height(BADGE)
        .center_y(BADGE)
        .style(move |t| {
            let sem = theme::semantic(t);
            let (fill, ink) = if mention {
                (sem.highlight, sem.highlight_text)
            } else {
                (sem.badge, sem.badge_text)
            };
            container::Style {
                background: Some(Background::Color(fill)),
                text_color: Some(ink),
                border: border::rounded(BADGE / 2.0)
                    .color(sem.sidebar)
                    .width(BADGE_OUTLINE),
                ..container::Style::default()
            }
        });
    if single {
        label
            .width(BADGE)
            .align_x(iced::alignment::Horizontal::Center)
            .into()
    } else {
        label.padding([0.0, 5.0]).into()
    }
}

fn space_icon<'a>(
    space: &SpaceView,
    size: f32,
    radius: f32,
    avatars: &Avatars,
) -> Element<'a, Message> {
    let ready = space
        .avatar
        .as_ref()
        .and_then(|id| avatars.state(id))
        .and_then(|state| match state {
            AvatarState::Ready(handle) => Some(handle),
            AvatarState::Unavailable => None,
        });
    match ready {
        Some(handle) => image(handle.clone())
            .width(size)
            .height(size)
            .border_radius(radius)
            .into(),
        None => {
            let name = space_name(space);
            let label = initials(&name);
            let fill = (label != NEUTRAL_INITIALS).then(|| placeholder_color(&space.id));
            if size <= MINI {
                let first: String = label.chars().take(1).collect();
                mini_round(first, fill, size, radius)
            } else if size < ICON {
                sized_round(label, fill, size, radius, 12)
            } else {
                round(label, fill, radius)
            }
        }
    }
}

/// The muted colour when `fill` is `None`.
fn round<'a>(label: String, fill: Option<Color>, radius: f32) -> Element<'a, Message> {
    sized_round(label, fill, ICON, radius, 15)
}

fn mini_round<'a>(
    label: String,
    fill: Option<Color>,
    size: f32,
    radius: f32,
) -> Element<'a, Message> {
    sized_round(label, fill, size, radius, 10)
}

fn sized_round<'a>(
    label: String,
    fill: Option<Color>,
    size: f32,
    radius: f32,
    font: u32,
) -> Element<'a, Message> {
    container(text(label).size(font).color(Color::WHITE))
        .width(size)
        .height(size)
        .center_x(size)
        .center_y(size)
        .style(move |t| container::Style {
            background: Some(Background::Color(
                fill.unwrap_or_else(|| theme::semantic(t).muted),
            )),
            border: border::rounded(radius),
            ..container::Style::default()
        })
        .into()
}

/// A squircle with a preview of the folder's first four spaces.
fn folder_icon<'a>(
    folder: &RailFolder<'a>,
    radius: f32,
    avatars: &Avatars,
) -> Element<'a, Message> {
    let cell = |at: usize| -> Element<'a, Message> {
        match folder.spaces.get(at) {
            Some(space) => space_icon(space, MINI, 5.0, avatars),
            None => space().width(MINI).height(MINI).into(),
        }
    };
    container(
        column![
            row![cell(0), cell(1)].spacing(2),
            row![cell(2), cell(3)].spacing(2)
        ]
        .spacing(2),
    )
    .width(ICON)
    .height(ICON)
    .center_x(ICON)
    .center_y(ICON)
    .style(move |t| container::Style {
        background: Some(Background::Color(theme::semantic(t).surface_raised)),
        border: border::rounded(radius),
        ..container::Style::default()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use twicecat_core::api::RoomId;

    use super::*;

    fn counts(notifications: u64, highlights: u64, unread: bool) -> UnreadCountsView {
        UnreadCountsView {
            notifications,
            highlights,
            unread,
        }
    }

    #[test]
    fn the_name_is_one_capped_line_with_a_placeholder() {
        let mut space = SpaceView {
            id: RoomId::from("!s:x"),
            name: "  ".into(),
            avatar: None,
            level: 0,
            children: 0,
            rooms: Vec::new(),
        };
        assert_eq!(space_name(&space), crate::text_safety::NAME_PLACEHOLDER);
        space.name = format!("a\nb{}", "z".repeat(1000));
        let name = space_name(&space);
        assert!(!name.contains('\n') && name.chars().count() <= MAX_NAME_CHARS);
    }

    #[test]
    fn the_rail_has_two_widths_and_the_choice_picks_one() {
        assert_eq!(RAIL_COLLAPSED_WIDTH, 72.0);
        assert_eq!(RAIL_EXPANDED_WIDTH, 200.0);
        assert_eq!(rail_width(false), RAIL_COLLAPSED_WIDTH);
        assert_eq!(rail_width(true), RAIL_EXPANDED_WIDTH);
    }

    #[test]
    fn the_wide_label_is_cleaned_capped_and_never_empty() {
        let budget = label_budget();
        assert!(budget >= 8, "room for a few letters");
        // Bidi controls, a line break and a long tail.
        let hostile = format!("a\u{202E}b\nc\u{2066}{}", "z".repeat(500));
        let label = rail_label(&hostile);
        assert!(!label.contains('\n'), "{label:?}");
        assert!(
            !label
                .chars()
                .any(|c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')),
            "{label:?}"
        );
        assert!(label.chars().count() <= budget, "{label:?}");
        assert!(label.ends_with(crate::text_safety::ELLIPSIS), "{label:?}");
        // A short name is kept whole; a blank one reads as the placeholder.
        assert_eq!(rail_label("Home"), "Home");
        assert_eq!(rail_label("  "), crate::text_safety::NAME_PLACEHOLDER);
        // A name of 500 emoji is capped too.
        let emoji = "\u{1F600}".repeat(500);
        assert!(rail_label(&emoji).chars().count() <= budget);
    }

    #[test]
    fn the_pill_is_0_8_20_or_32_and_the_strongest_state_wins() {
        let h = |selected, hover, unread| pill_height(ItemState::of(selected, hover, unread));
        assert_eq!(h(false, false, false), 0.0);
        assert_eq!(h(false, false, true), 8.0);
        assert_eq!(h(false, true, false), 20.0);
        assert_eq!(h(true, false, false), 32.0);
        // Hover wins over unread; selected wins over hover.
        assert_eq!(h(false, true, true), 20.0);
        assert_eq!(h(true, true, false), 32.0);
        assert_eq!(h(true, true, true), 32.0);
        assert_eq!(h(true, false, true), 32.0);
    }

    #[test]
    fn the_icon_is_a_circle_idle_and_a_squircle_when_hovered_or_selected() {
        assert_eq!(icon_radius(ItemState::Default), 22.0);
        assert_eq!(icon_radius(ItemState::Unread), 22.0);
        assert_eq!(icon_radius(ItemState::Hover), 14.0);
        assert_eq!(icon_radius(ItemState::Selected), 14.0);
        // The radius of the idle circle is half the icon.
        assert_eq!(icon_radius(ItemState::Default) * 2.0, ICON);
    }

    #[test]
    fn the_badge_shows_mentions_first_then_notifications_and_never_unread_alone() {
        let b = |c| badge_text(&c);
        assert_eq!(
            b(counts(9, 2, true)),
            Some(RailBadge {
                text: "2".into(),
                mention: true
            })
        );
        assert_eq!(
            b(counts(9, 0, true)),
            Some(RailBadge {
                text: "9".into(),
                mention: false
            })
        );
        assert_eq!(b(counts(0, 0, true)), None, "the pill says plain unread");
        assert_eq!(b(counts(0, 0, false)), None);
    }

    #[test]
    fn the_badge_caps_at_99_plus() {
        let text = |n, h| badge_text(&counts(n, h, true)).expect("a badge").text;
        assert_eq!(text(99, 0), "99");
        assert_eq!(text(100, 0), "99+");
        assert_eq!(text(u64::MAX, 0), "99+");
        assert_eq!(text(0, 100), "99+");
        assert_eq!(
            text(500, 3),
            "3",
            "mentions first, whatever the notifications"
        );
    }

    #[test]
    fn the_pill_follows_any_sign_of_unread() {
        assert!(!is_unread(&counts(0, 0, false)));
        assert!(is_unread(&counts(0, 0, true)));
        assert!(is_unread(&counts(1, 0, false)));
        assert!(is_unread(&counts(0, 1, false)));
    }

    #[test]
    fn the_separator_is_at_least_3_to_1_against_the_rail_in_every_test_theme() {
        for t in theme::test_themes() {
            let rail = theme::semantic(&t).sidebar;
            let drawn = separator_color(&t);
            let alpha = separator_alpha(&t);
            assert_eq!(drawn.a, alpha);
            assert!(alpha >= SEPARATOR_ALPHA_MIN, "never fainter than 20 %");
            // What the renderer paints: the colour at that alpha over the rail.
            let seen = wash(drawn, rail, drawn.a);
            let ratio = theme::contrast(seen, rail);
            assert!(
                ratio >= 3.0,
                "separator on the rail: {ratio} (alpha {alpha})"
            );
            // The least alpha that does it: one step less would not.
            if alpha > SEPARATOR_ALPHA_MIN + 0.001 {
                let weaker = wash(drawn, rail, alpha - 0.05);
                assert!(
                    theme::contrast(weaker, rail) < 3.0,
                    "{alpha} is more than needed"
                );
            }
        }
    }

    #[test]
    fn the_rail_marks_read_on_the_rail_background_in_every_test_theme() {
        for t in theme::test_themes() {
            let p = t.palette();
            let s = theme::semantic(&t);
            let d = |a, b| theme::delta_e76(a, b);
            // The badges, the pill and the ring part from the rail.
            for (what, c) in [
                ("badge", s.badge),
                ("mention badge", s.highlight),
                ("pill", p.text),
                ("ring", s.focus),
            ] {
                assert!(
                    d(c, s.sidebar) >= 20.0,
                    "{what} on the rail: {}",
                    d(c, s.sidebar)
                );
            }
            // The label is readable on both badges.
            for fill in [s.badge, s.highlight] {
                assert!(theme::contrast(s.badge_text, fill) >= 4.5);
                assert!(theme::contrast(s.highlight_text, fill) >= 4.5);
            }
            // The folder tile and the band can be told from the rail.
            assert!(d(s.surface_raised, s.sidebar) >= 2.0, "folder tile");
            assert!(d(s.surface, s.sidebar) >= 2.0, "band");
        }
    }
}

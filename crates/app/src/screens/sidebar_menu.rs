//! The options cards of the spaces rail and of a space's room list, and the
//! name dialog. Space and folder names are other people's text or the user's:
//! they pass through `text_safety`.

use iced::widget::{Column, column, pick_list, responsive, space, stack, text_input};
use iced::{Element, Fill};
use twicecat_core::api::{RoomId, RoomSummary, SectionKey, SidebarLabel};

use crate::room_list::row_name;
use crate::screens::room_dialogs::error_line;
use crate::screens::spaces_sidebar::space_name;
use crate::sections::{Line, drawn_sections, spot_of};
use crate::sidebar_menu::{
    Entry, NAME_ID, NameDialog, Pick, PickChoice, Purpose, SidebarMenu, SidebarMenuMessage, Target,
    entries, folder_choices, place_of, room_entries, section_choices, section_entries, tag_entries,
    tree_entry,
};
use crate::spaces::RailItem;
use crate::state::{App, Message};
use crate::text_safety::{MAX_NAME_CHARS, name_or_placeholder};
use crate::ui::kit::{
    self, dialog, dialog_footer, dialog_header, field, muted, primary_button, secondary_button,
    words,
};
use crate::ui::tokens;

pub const CARD_WIDTH: f32 = 380.0;

fn msg(message: SidebarMenuMessage) -> Message {
    Message::SidebarMenu(message)
}

/// Always a stack of two, so opening a card keeps the timeline's scroll offset
/// and the composer's state.
pub fn layer<'a>(base: Element<'a, Message>, app: &'a App) -> Element<'a, Message> {
    stack([base, top(app).unwrap_or_else(|| space().into())]).into()
}

fn top(app: &App) -> Option<Element<'_, Message>> {
    let menu = app.sidebar_menu.as_ref()?;
    Some(
        responsive(move |size| match menu {
            SidebarMenu::Card { target, error } => card(app, target, *error, size.height),
            SidebarMenu::Sort => crate::screens::room_list_pane::sort_card(app, size.height),
            SidebarMenu::Add => crate::screens::room_list_pane::add_card(size.height),
            SidebarMenu::Account => crate::screens::main_view::account_card(app, size.height),
            SidebarMenu::Name(dialog) => name_dialog(dialog, size.height),
        })
        .into(),
    )
}

/// The space's name, or the folder's (or "Folder").
fn title_of(app: &App, items: &[RailItem<'_>], target: &Target) -> String {
    match target {
        Target::Space(id) => space_title(app, id),
        Target::Folder(id) => items
            .iter()
            .find_map(|item| match item {
                RailItem::Folder(folder) if folder.id == *id => Some(folder.name),
                _ => None,
            })
            .flatten()
            .map_or_else(
                || "Folder".to_owned(),
                |name| name_or_placeholder(name, MAX_NAME_CHARS),
            ),
        // These have their own title: see `section_card` and `room_card`.
        Target::Section { .. } | Target::Room { .. } | Target::FlatRoom(_) | Target::List(_) => {
            String::new()
        }
    }
}

fn space_title(app: &App, id: &RoomId) -> String {
    app.spaces
        .spaces()
        .iter()
        .find(|space| space.id == *id)
        .map_or_else(|| "Space".to_owned(), space_name)
}

fn card<'a>(
    app: &'a App,
    target: &'a Target,
    error: Option<&'static str>,
    window_height: f32,
) -> Element<'a, Message> {
    match target {
        Target::Space(_) | Target::Folder(_) => rail_card(app, target, error, window_height),
        Target::Section { key, .. } => section_card(app, key, error, window_height),
        Target::Room { space, room } => room_card(app, space, room, error, window_height),
        Target::FlatRoom(room) => flat_room_card(app, room, error, window_height),
        Target::List(space) => list_card(app, space, error, window_height),
    }
}

fn list_card<'a>(
    app: &'a App,
    space: &RoomId,
    error: Option<&'static str>,
    window_height: f32,
) -> Element<'a, Message> {
    let title = space_title(app, space);
    let mut body: Column<'a, Message> = Column::new().spacing(tokens::S);
    for entry in entries(&Target::List(space.clone()), false) {
        body = body.push(entry_button(entry, true));
    }
    frame(title, body.push(error_line(error)), window_height)
}

/// A card of the sidebar with a Close button at the end.
pub(crate) fn frame<'a>(
    title: String,
    body: Column<'a, Message>,
    window_height: f32,
) -> Element<'a, Message> {
    dialog(
        dialog_header(title, msg(SidebarMenuMessage::Close)),
        body.into(),
        Some(dialog_footer(vec![
            secondary_button("Close", Some(msg(SidebarMenuMessage::Close))).into(),
        ])),
        CARD_WIDTH,
        window_height,
    )
}

fn entry_button<'a>(entry: Entry, enabled: bool) -> Element<'a, Message> {
    secondary_button(
        entry.label(),
        enabled.then(|| msg(SidebarMenuMessage::Entry(entry))),
    )
    .width(Fill)
    .into()
}

fn section_card<'a>(
    app: &'a App,
    key: &SectionKey,
    error: Option<&'static str>,
    window_height: f32,
) -> Element<'a, Message> {
    let lines = app.section_lines().unwrap_or_default();
    let drawn = drawn_sections(&lines);
    let at = drawn.iter().position(|k| k == key);
    let (collapsed, title) = lines
        .iter()
        .find_map(|line| match line {
            Line::Header(header) if header.key == *key => {
                Some((header.collapsed, row_name(header.name)))
            }
            _ => None,
        })
        .unwrap_or((false, "Section".to_owned()));
    let mut body: Column<'a, Message> = Column::new().spacing(tokens::S);
    for entry in section_entries(key, collapsed) {
        let enabled = match entry {
            Entry::MoveUp => at.is_some_and(|n| n > 0),
            Entry::MoveDown => at.is_some_and(|n| n + 1 < drawn.len()),
            _ => true,
        };
        body = body.push(entry_button(entry, enabled));
    }
    frame(title, body.push(error_line(error)), window_height)
}

/// The card of a room row of a space's sectioned list.
fn room_card<'a>(
    app: &'a App,
    space: &RoomId,
    room: &RoomId,
    error: Option<&'static str>,
    window_height: f32,
) -> Element<'a, Message> {
    let lines = app.section_lines().unwrap_or_default();
    let spot = spot_of(&lines, room);
    let summary = app.room(room);
    let title = summary.map_or_else(|| "Room".to_owned(), |r| row_name(&r.name));
    let mut body: Column<'a, Message> = Column::new().spacing(tokens::S);
    let mut current = None;
    if let Some(spot) = &spot {
        if let SectionKey::Custom(id) = spot.section {
            current = Some(id);
        }
        for entry in room_entries(&spot.section) {
            let enabled = match entry {
                Entry::MoveUp => spot.index > 0,
                Entry::MoveDown => spot.index + 1 < spot.rooms.len(),
                _ => true,
            };
            body = body.push(entry_button(entry, enabled));
        }
        body = tag_buttons(body, summary);
    }
    let custom = app
        .sidebar
        .layout()
        .and_then(|layout| layout.spaces.iter().find(|s| s.space == *space))
        .map_or(&[][..], |record| record.custom.as_slice());
    body = body.push(field(
        "Move to section",
        pick_menu(
            section_choices(custom, current),
            "Choose a section\u{2026}",
            SidebarMenuMessage::Section,
        ),
    ));
    frame(title, body.push(error_line(error)), window_height)
}

/// Shared by both room cards. The tags are kept on the homeserver, so they are
/// worded after the room's flags.
fn tag_buttons<'a>(
    mut body: Column<'a, Message>,
    summary: Option<&RoomSummary>,
) -> Column<'a, Message> {
    let (favourite, low) = summary.map_or((false, false), |r| (r.is_favourite, r.is_low_priority));
    for entry in tag_entries(favourite, low) {
        body = body.push(entry_button(entry, true));
    }
    body
}

/// The card of a room row of the flat list: only the tags, since a move, a star
/// or a section needs a space's list.
fn flat_room_card<'a>(
    app: &'a App,
    room: &RoomId,
    error: Option<&'static str>,
    window_height: f32,
) -> Element<'a, Message> {
    let summary = app.room(room);
    let title = summary.map_or_else(|| "Room".to_owned(), |r| row_name(&r.name));
    let body = tag_buttons(Column::new().spacing(tokens::S), summary);
    frame(title, body.push(error_line(error)), window_height)
}

fn rail_card<'a>(
    app: &'a App,
    target: &'a Target,
    error: Option<&'static str>,
    window_height: f32,
) -> Element<'a, Message> {
    let items = app.spaces.rail_items(app.sidebar.layout());
    let place = place_of(&items, target);
    let can = |entry: Entry| match entry {
        Entry::MoveUp => place.is_some_and(|p| p.can_up),
        Entry::MoveDown => place.is_some_and(|p| p.can_down),
        _ => true,
    };
    let in_folder = place.is_some_and(|p| p.in_folder);
    let mut body: Column<'a, Message> = Column::new().spacing(tokens::S);
    for entry in entries(target, in_folder) {
        body = body.push(entry_button(entry, can(entry)));
    }
    if let Target::Space(id) = target {
        let has_subs = !app.spaces.sub_spaces(id).is_empty();
        if let Some(entry) = tree_entry(has_subs, app.rail_expanded.contains(id)) {
            body = body.push(entry_button(entry, true));
        }
        let choices = folder_choices(&items, id);
        body = body.push(field(
            "Move to folder",
            pick_menu(
                choices,
                "Choose a folder\u{2026}",
                SidebarMenuMessage::Folder,
            ),
        ));
    }
    frame(
        title_of(app, &items, target),
        body.push(error_line(error)),
        window_height,
    )
}

/// Nothing is chosen at first: a choice moves the item and closes the card.
fn pick_menu<'a>(
    choices: Vec<PickChoice>,
    placeholder: &'static str,
    on_pick: fn(Pick) -> SidebarMenuMessage,
) -> Element<'a, Message> {
    kit::menu(
        pick_list(choices, None::<PickChoice>, move |choice| {
            msg(on_pick(choice.id))
        })
        .placeholder(placeholder)
        .style(kit::menu_style)
        .width(Fill),
    )
}

fn name_dialog(dialog_state: &NameDialog, window_height: f32) -> Element<'_, Message> {
    let limit = format!("Up to {} characters.", SidebarLabel::MAX_CHARS);
    let (title, note, submit) = match dialog_state.purpose {
        Purpose::NewFolder(_) => (
            "New folder",
            format!("Name the folder, or leave the name blank. {limit}"),
            "Create",
        ),
        Purpose::RenameFolder(_) => (
            "Rename folder",
            format!("{limit} Leave it blank to remove the name."),
            "Save",
        ),
        Purpose::NewSection { .. } => (
            "New section",
            format!("Name the section. {limit}"),
            "Create",
        ),
        Purpose::RenameSection { .. } => ("Rename section", limit, "Save"),
    };
    let placeholder = if dialog_state.purpose.is_section() {
        "Section name"
    } else {
        "Folder name"
    };
    let input = text_input(placeholder, &dialog_state.text)
        .style(kit::text_input_style)
        .id(NAME_ID)
        .on_input(|text| msg(SidebarMenuMessage::NameInput(text)))
        .on_submit(msg(SidebarMenuMessage::NameSubmit))
        .padding(tokens::S);
    let body = column![
        words(note).size(tokens::BODY).style(muted),
        input,
        error_line(dialog_state.error),
    ]
    .spacing(tokens::M);
    dialog(
        dialog_header(title, msg(SidebarMenuMessage::Close)),
        body.into(),
        Some(dialog_footer(vec![
            secondary_button("Cancel", Some(msg(SidebarMenuMessage::Close))).into(),
            primary_button(submit, Some(msg(SidebarMenuMessage::NameSubmit))).into(),
        ])),
        CARD_WIDTH,
        window_height,
    )
}

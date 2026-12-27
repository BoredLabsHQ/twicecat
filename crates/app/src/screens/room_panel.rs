//! The room panel: a column beside the room pane with the Members, Info and
//! Thread tabs.

use chrono::Local;
use iced::widget::text::Wrapping;
use iced::widget::{Column, Row, button, column, container, row, space, text, text_input};
use iced::{Element, Fill};
use twicecat_core::api::MessageText;

use crate::dates;
use crate::layout::PaneLayout;
use crate::room_panel::{RoomPanelMessage, RoomPanelTab};
use crate::screens::main_view::{self, rich_env};
use crate::screens::timeline_pane::{self, Pane};
use crate::screens::{members, room_settings};
use crate::state::{App, Message};
use crate::threads::{PANEL_WIDTH, THREAD_INPUT_ID, ThreadPanel, ThreadsMessage};
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::tokens;

/// An empty slot when closed, so the room timeline's scroll and the composer's
/// focus survive.
pub fn slot(app: &App, layout: PaneLayout) -> Element<'_, Message> {
    if layout.room_panel && app.room_panel_shown() {
        view(app, layout.panel_fills)
    } else {
        space().width(0).into()
    }
}

/// With `fills` (a narrow window) the room header is out of sight, so this one
/// carries the room's name and the trust tag.
fn header<'a>(app: &'a App, fills: bool) -> Element<'a, Message> {
    let mut head: Vec<Element<'a, Message>> = Vec::new();
    if fills {
        head.push(main_view::panel_title(
            app,
            text(tab_label(app.room_panel.tab)).size(tokens::TITLE),
            true,
        ));
        if let Some(trust) = main_view::trust_strip(app) {
            head.push(trust);
        }
    }
    head.push(tab_strip(app));
    head.push(space().width(Fill).into());
    head.push(kit::icon_button(
        Icon::Close,
        Message::RoomPanel(RoomPanelMessage::Close),
    ));
    Row::with_children(head)
        .spacing(tokens::S)
        .align_y(iced::Center)
        .into()
}

/// Thread is there only while a thread is open.
fn tab_strip(app: &App) -> Element<'_, Message> {
    let thread = app.threads.panel.is_some().then_some(RoomPanelTab::Thread);
    let tabs = [RoomPanelTab::Members, RoomPanelTab::Info]
        .into_iter()
        .chain(thread);
    row(tabs.map(|tab| {
        button(
            text(tab_label(tab))
                .size(tokens::CAPTION)
                .wrapping(Wrapping::None),
        )
        .on_press(Message::RoomPanel(RoomPanelMessage::Tab(tab)))
        .padding([tokens::XS, tokens::S])
        .style(kit::filter_chip_style(tab == app.room_panel.tab))
        .into()
    }))
    .spacing(tokens::XS)
    .into()
}

fn tab_label(tab: RoomPanelTab) -> &'static str {
    match tab {
        RoomPanelTab::Members => "Members",
        RoomPanelTab::Info => "Info",
        RoomPanelTab::Thread => "Thread",
    }
}

/// With `fills` it takes the room pane's width.
fn view(app: &App, fills: bool) -> Element<'_, Message> {
    let content: Element<'_, Message> = match (app.room_panel.tab, &app.threads.panel) {
        (RoomPanelTab::Thread, Some(panel)) => thread_body(app, panel),
        (RoomPanelTab::Members, _) => members::view(app),
        (RoomPanelTab::Info, _) => room_settings::view(app),
        (tab, _) => text(tab_label(tab)).size(tokens::BODY).into(),
    };
    main_view::side_panel(header(app, fills), content, PANEL_WIDTH, fills)
}

fn thread_body<'a>(app: &'a App, panel: &'a ThreadPanel) -> Element<'a, Message> {
    let theme = app.current_theme();
    let timeline = container(main_view::timeline_layer(
        timeline_pane::view_pane(
            &panel.timeline,
            dates::now_ms(),
            &Local,
            rich_env(app, &theme),
            Pane::THREAD,
        ),
        main_view::picker_layer(app, true),
    ))
    .height(Fill);
    Column::from_vec(vec![timeline.into(), composer(panel, !app.room_covered())])
        .spacing(8)
        .width(Fill)
        .height(Fill)
        .into()
}

/// One line only: Enter sends.
fn composer(panel: &ThreadPanel, enabled: bool) -> Element<'_, Message> {
    let submit = Message::Threads(ThreadsMessage::Submit);
    let attach = kit::secondary_button(
        "Attach\u{2026}",
        enabled.then_some(Message::Threads(ThreadsMessage::Attach)),
    );
    let field = text_input("Reply in thread", &panel.draft)
        .style(kit::text_input_style)
        .id(THREAD_INPUT_ID)
        .on_input_maybe(
            enabled
                .then_some(|text| Message::Threads(ThreadsMessage::Draft(MessageText::from(text)))),
        )
        .on_submit_maybe(enabled.then(|| submit.clone()));
    let send = kit::primary_button(
        "Send",
        (enabled && !panel.draft.trim().is_empty()).then_some(submit),
    );
    column![row![field, send].spacing(6), attach]
        .spacing(6)
        .into()
}

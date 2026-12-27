//! The room panel: the column at the right of the room pane, with the members,
//! info and thread tabs. The thread itself lives in [`crate::threads`].

use crate::state::{App, Message};
use iced::Task;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoomPanelTab {
    #[default]
    Members,
    Info,
    /// Only while a thread is open.
    Thread,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomPanel {
    pub tab: RoomPanelTab,
    /// Shown only with a room selected too (see [`App::room_panel_shown`]).
    pub open: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomPanelMessage {
    Open(RoomPanelTab),
    /// The open thread stays.
    Tab(RoomPanelTab),
    /// The thread closes with it.
    Close,
}

impl App {
    pub fn room_panel_shown(&self) -> bool {
        self.room_panel.open && self.selected.is_some()
    }

    /// Members and Info need a joined room: an invitation has neither.
    fn tab_available(&self, tab: RoomPanelTab) -> bool {
        match tab {
            RoomPanelTab::Thread => self.threads.panel.is_some(),
            RoomPanelTab::Members | RoomPanelTab::Info => self.panel_room().is_some(),
        }
    }

    pub(crate) fn members_tab_shown(&self) -> bool {
        self.room_panel_shown() && self.room_panel.tab == RoomPanelTab::Members
    }

    pub(crate) fn info_tab_shown(&self) -> bool {
        self.room_panel_shown() && self.room_panel.tab == RoomPanelTab::Info
    }

    /// Clears the state of hidden tabs, so none keeps or fills in a room's
    /// members or settings.
    pub(crate) fn sync_tabs(&mut self) {
        if !self.members_tab_shown() {
            self.rooms_ui.close_members();
        }
        if !self.info_tab_shown() {
            self.rooms_ui.close_info();
        }
    }

    pub(crate) fn on_room_panel(&mut self, message: RoomPanelMessage) -> Task<Message> {
        let task = match message {
            RoomPanelMessage::Open(tab) => {
                if self.selected.is_some() && self.tab_available(tab) {
                    self.room_panel = RoomPanel { tab, open: true };
                }
                Task::none()
            }
            RoomPanelMessage::Tab(tab) => {
                if self.room_panel_shown() && self.tab_available(tab) {
                    self.room_panel.tab = tab;
                }
                Task::none()
            }
            RoomPanelMessage::Close => {
                self.room_panel.open = false;
                self.close_thread_panel()
            }
        };
        self.sync_tabs();
        if self.members_tab_shown() && self.rooms_ui.members_panel.is_none() {
            return Task::batch([task, self.open_members()]);
        }
        if self.info_tab_shown() && self.rooms_ui.settings.is_none() {
            return Task::batch([task, self.open_info()]);
        }
        task
    }

    /// A panel on another tab stays open.
    pub(crate) fn thread_gone(&mut self) {
        if self.room_panel.tab == RoomPanelTab::Thread {
            self.room_panel.open = false;
        }
    }
}

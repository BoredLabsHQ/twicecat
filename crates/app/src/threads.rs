//! The thread panel: a second timeline beside the room's, and its composer.
//! Core events apply only while their room and root are the open pair, so a
//! late event for another thread is dropped. Item IDs are
//! `thread:{opening}:{root}:{n}`, so the media cache and the action messages
//! need no thread root. Nothing here logs thread text.

use std::fmt;

use iced::Task;
use iced::widget::{operation, scrollable};
use twicecat_core::api::{
    Command, CoreEvent, EventId, ListDiff, MessageKind, MessageText, OutgoingMessage,
    PaginationState, RoomId, TextFormat, ThreadSummaryView, TimelineItem,
};

use crate::composer::{self, Typed};
use crate::room_panel::{RoomPanel, RoomPanelTab};
use crate::screens::timeline_pane::sender_label;
use crate::state::{App, Message, command_error_text};
use crate::text_safety::one_line_capped;
use crate::timeline::{Effects, TimelineView};

/// In pixels.
pub const PANEL_WIDTH: f32 = 340.0;

pub const THREAD_SCROLL_ID: &str = "thread-timeline";

pub const THREAD_INPUT_ID: &str = "thread-composer";

const MAX_SUMMARY_NAME_CHARS: usize = 24;
const MAX_SUMMARY_PREVIEW_CHARS: usize = 60;

/// "N replies · name: preview". The name and the preview come from other
/// people: one line each, capped.
pub fn summary_text(summary: &ThreadSummaryView) -> String {
    let count = match summary.replies {
        1 => "1 reply".to_owned(),
        n => format!("{n} replies"),
    };
    let preview = summary
        .latest_preview
        .as_deref()
        .map(|p| one_line_capped(p, MAX_SUMMARY_PREVIEW_CHARS))
        .filter(|p| !p.trim().is_empty());
    let name = summary.latest_sender.as_ref().map(|sender| {
        one_line_capped(
            &sender_label(summary.latest_sender_name.as_deref(), false, sender),
            MAX_SUMMARY_NAME_CHARS,
        )
    });
    match (name, preview) {
        (Some(name), Some(preview)) => format!("{count} \u{b7} {name}: {preview}"),
        (Some(name), None) => format!("{count} \u{b7} {name}"),
        (None, _) => count,
    }
}

/// A message into the thread of `root`.
fn thread_message(
    room_id: &RoomId,
    root: &EventId,
    (kind, format, body): (MessageKind, TextFormat, String),
) -> OutgoingMessage {
    OutgoingMessage {
        room_id: room_id.clone(),
        text: MessageText::from(body),
        mentions: Vec::new(),
        reply_to: None,
        kind,
        format,
        thread_root: Some(root.clone()),
    }
}

pub struct ThreadPanel {
    pub room_id: RoomId,
    pub root: EventId,
    pub timeline: TimelineView,
    pub draft: String,
}

impl ThreadPanel {
    fn new(room_id: RoomId, root: EventId) -> Self {
        Self {
            room_id,
            root,
            timeline: TimelineView::default(),
            draft: String::new(),
        }
    }

    pub fn is(&self, room_id: &RoomId, root: &EventId) -> bool {
        self.room_id == *room_id && self.root == *root
    }
}

impl fmt::Debug for ThreadPanel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadPanel")
            .field("room_id", &self.room_id)
            .field("root", &self.root)
            .field("timeline", &self.timeline)
            .field("draft", &self.draft.chars().count())
            .finish()
    }
}

/// Unsent replies kept when their panel closes, until it opens again or the
/// session ends.
const MAX_KEPT_DRAFTS: usize = 32;

#[derive(Default)]
pub struct ThreadsModel {
    pub panel: Option<ThreadPanel>,
    /// Unsent replies by room and root. User text: `Debug` shows a count.
    /// The oldest first.
    drafts: Vec<((RoomId, EventId), String)>,
}

impl fmt::Debug for ThreadsModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadsModel")
            .field("panel", &self.panel)
            .field("drafts", &self.drafts.len())
            .finish()
    }
}

impl ThreadsModel {
    /// Closes the panel, keeping its unsent reply for when it opens again.
    fn take_panel(&mut self) -> Option<ThreadPanel> {
        let mut panel = self.panel.take()?;
        let key = (panel.room_id.clone(), panel.root.clone());
        self.drafts.retain(|(kept, _)| *kept != key);
        if !panel.draft.trim().is_empty() {
            if self.drafts.len() >= MAX_KEPT_DRAFTS {
                self.drafts.remove(0);
            }
            self.drafts.push((key, std::mem::take(&mut panel.draft)));
        }
        Some(panel)
    }

    fn kept_draft(&mut self, room_id: &RoomId, root: &EventId) -> String {
        let at = self
            .drafts
            .iter()
            .position(|((room, thread), _)| room == room_id && thread == root);
        at.map(|at| self.drafts.remove(at).1).unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub enum ThreadsMessage {
    Open(EventId),
    Close,
    Draft(MessageText),
    Submit,
    Attach,
    Scrolled(scrollable::Viewport),
    Measured { id: String, height: f32 },
}

impl App {
    pub(crate) fn on_threads(&mut self, message: ThreadsMessage) -> Task<Message> {
        match message {
            ThreadsMessage::Open(root) => self.open_thread(root),
            ThreadsMessage::Close => self.close_thread_panel(),
            ThreadsMessage::Draft(text) => {
                if let Some(panel) = &mut self.threads.panel {
                    text.expose().clone_into(&mut panel.draft);
                }
                Task::none()
            }
            ThreadsMessage::Submit => self.submit_thread(),
            ThreadsMessage::Attach => self.attach_to_thread(),
            ThreadsMessage::Scrolled(viewport) => {
                let bounds = viewport.bounds();
                // Anchored at the bottom, like the room's timeline.
                let effects = match &mut self.threads.panel {
                    Some(panel) => panel.timeline.scrolled(
                        viewport.absolute_offset().y,
                        bounds.height,
                        bounds.width,
                    ),
                    None => return Task::none(),
                };
                self.thread_effects(effects)
            }
            ThreadsMessage::Measured { id, height } => {
                let effects = match &mut self.threads.panel {
                    Some(panel) => panel.timeline.row_measured(&id, height),
                    None => return Task::none(),
                };
                self.thread_effects(effects)
            }
        }
    }

    /// Sends one `OpenThread`, with a fresh model, unless the thread is open already.
    fn open_thread(&mut self, root: EventId) -> Task<Message> {
        let Some(room_id) = self.selected.clone() else {
            return Task::none();
        };
        if self
            .threads
            .panel
            .as_ref()
            .is_some_and(|panel| panel.is(&room_id, &root))
        {
            self.room_panel = RoomPanel {
                tab: RoomPanelTab::Thread,
                open: true,
            };
            return operation::focus(THREAD_INPUT_ID);
        }
        self.drop_thread_uploads();
        self.threads.take_panel();
        let mut panel = ThreadPanel::new(room_id.clone(), root.clone());
        panel.timeline.set_density(self.density());
        panel.draft = self.threads.kept_draft(&room_id, &root);
        self.threads.panel = Some(panel);
        self.room_panel = RoomPanel {
            tab: RoomPanelTab::Thread,
            open: true,
        };
        Task::batch([
            self.send(Command::OpenThread { room_id, root }),
            crate::timeline::scroll_to(THREAD_SCROLL_ID, 0.0),
            operation::focus(THREAD_INPUT_ID),
        ])
    }

    pub(crate) fn close_thread_panel(&mut self) -> Task<Message> {
        if self.threads.take_panel().is_none() {
            return Task::none();
        }
        self.drop_thread_uploads();
        self.thread_gone();
        self.send(Command::CloseThread)
    }

    /// For uploads from the room's composer, a drop or a paste: clears the thread
    /// root, unless a confirmation is open already (its target stays).
    pub(crate) fn uploads_for_room(&mut self) {
        if self.uploads.dialog.is_none() {
            self.uploads.thread_root = None;
        }
    }

    /// Does not tell the core, which closes its thread by itself when the room is
    /// left or the session ends.
    pub(crate) fn reset_threads(&mut self) {
        self.threads.take_panel();
        self.drop_thread_uploads();
        self.thread_gone();
    }

    /// Also forgets every kept reply: the session ended.
    pub(crate) fn forget_threads(&mut self) {
        self.threads = ThreadsModel::default();
        self.drop_thread_uploads();
        self.thread_gone();
    }

    /// An upload confirmation that was opened from the panel goes with it.
    fn drop_thread_uploads(&mut self) {
        if self.uploads.thread_root.take().is_some() {
            self.uploads.dialog = None;
        }
    }

    fn submit_thread(&mut self) -> Task<Message> {
        if self.room_covered() {
            return Task::none();
        }
        let Some(panel) = &mut self.threads.panel else {
            return Task::none();
        };
        let refused = match composer::typed(&panel.draft) {
            Typed::Message(kind, format, body) => {
                let message = thread_message(&panel.room_id, &panel.root, (kind, format, body));
                panel.draft.clear();
                return self.send(Command::Send(message));
            }
            Typed::UnknownCommand(name) => {
                format!("There is no command /{name}. Start with // to send it as text.")
            }
            Typed::CommandError(name) => command_error_text(&name),
            Typed::Blank => return Task::none(),
        };
        self.show_notice_text(refused)
    }

    fn attach_to_thread(&mut self) -> Task<Message> {
        let Some(root) = self.threads.panel.as_ref().map(|panel| panel.root.clone()) else {
            return Task::none();
        };
        self.uploads.thread_root = Some(root);
        self.attach_requested()
    }

    /// Events of any thread but the open one are dropped.
    pub(crate) fn on_thread_diff(
        &mut self,
        room_id: &RoomId,
        root: &EventId,
        diffs: Vec<ListDiff<TimelineItem>>,
    ) -> Task<Message> {
        let Some(panel) = self.threads.panel.as_mut().filter(|p| p.is(room_id, root)) else {
            return Task::none();
        };
        let effects = panel.timeline.apply_diffs(diffs);
        self.thread_effects(effects)
    }

    pub(crate) fn on_thread_pagination(
        &mut self,
        room_id: &RoomId,
        root: &EventId,
        state: PaginationState,
    ) -> Task<Message> {
        let Some(panel) = self.threads.panel.as_mut().filter(|p| p.is(room_id, root)) else {
            return Task::none();
        };
        let effects = panel.timeline.pagination_changed(state);
        self.thread_effects(effects)
    }

    fn thread_effects(&mut self, effects: Effects) -> Task<Message> {
        let Some(panel) = &self.threads.panel else {
            return Task::none();
        };
        let mut tasks = Vec::new();
        if let Some(y) = effects.scroll_to {
            tasks.push(crate::timeline::scroll_to(THREAD_SCROLL_ID, y));
        }
        if effects.paginate {
            let (room_id, root) = (panel.room_id.clone(), panel.root.clone());
            tasks.push(self.send(Command::PaginateThread { room_id, root }));
        }
        tasks.push(self.fetch_visible_thread_media());
        Task::batch(tasks)
    }

    pub(crate) fn thread_event(&mut self, event: CoreEvent) -> Task<Message> {
        match event {
            CoreEvent::ThreadDiff {
                room_id,
                root,
                diffs,
            } => self.on_thread_diff(&room_id, &root, diffs),
            CoreEvent::ThreadPagination {
                room_id,
                root,
                state,
            } => self.on_thread_pagination(&room_id, &root, state),
            _ => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use twicecat_core::api::UserId;

    fn summary(replies: u32, name: Option<&str>, preview: Option<&str>) -> ThreadSummaryView {
        ThreadSummaryView {
            replies,
            latest_sender: Some(UserId::from("@carol:x")),
            latest_sender_name: name.map(str::to_owned),
            latest_preview: preview.map(str::to_owned),
        }
    }

    #[test]
    fn the_summary_line_reads_like_element() {
        assert_eq!(
            summary_text(&summary(3, Some("Carol"), Some("see you"))),
            "3 replies \u{b7} Carol: see you"
        );
        assert_eq!(
            summary_text(&summary(1, Some("Carol"), None)),
            "1 reply \u{b7} Carol"
        );
        assert_eq!(
            summary_text(&summary(2, Some("Carol"), Some("  "))),
            "2 replies \u{b7} Carol"
        );
        let nobody = ThreadSummaryView {
            replies: 5,
            latest_sender: None,
            latest_sender_name: None,
            latest_preview: Some("x".into()),
        };
        assert_eq!(summary_text(&nobody), "5 replies");
    }

    #[test]
    fn the_summary_line_is_one_capped_line() {
        let text = summary_text(&summary(
            2,
            Some("Eve\n\u{202E}evil"),
            Some(&format!("a\nb{}", "z".repeat(500))),
        ));
        assert!(
            !text.contains('\n') && !text.contains('\u{202E}'),
            "{text:?}"
        );
        assert!(text.chars().count() < 120, "{}", text.chars().count());
    }

    #[test]
    fn the_panel_sends_markdown_into_its_thread() {
        let room = RoomId::from("!r:x");
        let root = EventId::from("$root:x");
        let Typed::Message(kind, format, body) = composer::typed("/me waves \n") else {
            panic!("a message");
        };
        let message = thread_message(&room, &root, (kind, format, body));
        assert_eq!(message.text.expose(), "waves");
        assert_eq!(message.kind, MessageKind::Emote);
        assert_eq!(message.thread_root.as_ref(), Some(&root));
        assert_eq!(message.room_id, room);
        assert!(message.reply_to.is_none() && message.mentions.is_empty());
        assert_eq!(message.format, TextFormat::Markdown);
        assert_eq!(composer::typed("  \n "), Typed::Blank);
    }

    #[test]
    fn debug_shows_counts_not_text() {
        let mut panel = ThreadPanel::new(RoomId::from("!r:x"), EventId::from("$root:x"));
        panel.draft = "secret-draft".into();
        let dbg = format!("{panel:?}");
        assert!(!dbg.contains("secret-draft"), "{dbg}");
    }
}

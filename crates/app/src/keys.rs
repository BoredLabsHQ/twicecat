//! The keyboard shortcuts: one table drives the key handling and the list in
//! Settings, so they cannot drift apart.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use iced::Task;
use twicecat_core::api::{RoomId, RoomListChoice, RoomSummary};

use crate::calls::CallMessage;
use crate::room_panel::RoomPanelMessage;
use crate::sessions::SessionsMessage;
use crate::settings::{SettingsMessage, Zoom};
use crate::state::{App, Message, Screen};
use crate::switcher::SwitcherMessage;
use crate::verification::VerificationMessage;
use crate::video::VideoMessage;

/// Which modifier is "Command" for the shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    /// Cmd is the command key.
    Mac,
    /// Ctrl is the command key.
    Other,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Shortcut {
    Settings,
    Attach,
    Switcher,
    ToggleRoomList,
    NextRoom,
    PreviousRoom,
    NextUnread,
    PreviousUnread,
    FocusNext,
    FocusPrevious,
    /// Close the topmost overlay or panel.
    Escape,
    SwitcherNext,
    SwitcherPrevious,
    ToggleMute,
    ToggleDeafen,
    ToggleCamera,
    ToggleShare,
    /// Accept the call whose card is on screen: iced 0.14 buttons take no keys, so the
    /// card's **Accept** needs a chord.
    AcceptRing,
    DeclineRing,
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeySpec {
    /// Lowercase.
    Char(char),
    Named(Named),
}

/// `command` is Ctrl (Cmd on macOS); see `keymap::Chord::from_trigger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Trigger {
    pub(crate) key: KeySpec,
    pub(crate) command: bool,
    pub(crate) shift: bool,
    pub(crate) alt: bool,
}

/// A row of the table. `bound` is `None` when a widget owns the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    /// The default keys as shown (Ctrl reads Cmd on macOS).
    pub keys: &'static str,
    pub action: &'static str,
    pub(crate) bound: Option<(Trigger, Shortcut)>,
}

const fn bound(
    keys: &'static str,
    action: &'static str,
    key: KeySpec,
    command: bool,
    shift: bool,
    alt: bool,
    shortcut: Shortcut,
) -> Binding {
    Binding {
        keys,
        action,
        bound: Some((
            Trigger {
                key,
                command,
                shift,
                alt,
            },
            shortcut,
        )),
    }
}

/// Keys a widget owns (the composer's Enter, say): shown, never matched.
const fn widget(keys: &'static str, action: &'static str) -> Binding {
    Binding {
        keys,
        action,
        bound: None,
    }
}

/// Every keyboard shortcut with its default keys, for the Settings list and
/// [`crate::keymap::Keymap`].
pub const SHORTCUTS: &[Binding] = &[
    bound(
        "Ctrl+K",
        "Switch room",
        KeySpec::Char('k'),
        true,
        false,
        false,
        Shortcut::Switcher,
    ),
    bound(
        "Ctrl+B",
        "Collapse or expand the room list",
        KeySpec::Char('b'),
        true,
        false,
        false,
        Shortcut::ToggleRoomList,
    ),
    bound(
        "Alt+Down",
        "Open the next room",
        KeySpec::Named(Named::ArrowDown),
        false,
        false,
        true,
        Shortcut::NextRoom,
    ),
    bound(
        "Alt+Up",
        "Open the previous room",
        KeySpec::Named(Named::ArrowUp),
        false,
        false,
        true,
        Shortcut::PreviousRoom,
    ),
    bound(
        "Ctrl+Shift+Down",
        "Open the next room with unread messages",
        KeySpec::Named(Named::ArrowDown),
        true,
        true,
        false,
        Shortcut::NextUnread,
    ),
    bound(
        "Ctrl+Shift+Up",
        "Open the previous room with unread messages",
        KeySpec::Named(Named::ArrowUp),
        true,
        true,
        false,
        Shortcut::PreviousUnread,
    ),
    bound(
        "Ctrl+U",
        "Attach a file to the open room",
        KeySpec::Char('u'),
        true,
        false,
        false,
        Shortcut::Attach,
    ),
    bound(
        "Ctrl+,",
        "Open Settings",
        KeySpec::Char(','),
        true,
        false,
        false,
        Shortcut::Settings,
    ),
    bound(
        "Ctrl+Shift+M",
        "In a call: mute or unmute the microphone",
        KeySpec::Char('m'),
        true,
        true,
        false,
        Shortcut::ToggleMute,
    ),
    bound(
        "Ctrl+Shift+D",
        "In a call: deafen or undeafen",
        KeySpec::Char('d'),
        true,
        true,
        false,
        Shortcut::ToggleDeafen,
    ),
    bound(
        "Ctrl+Shift+O",
        "In a call: turn the camera on or off",
        KeySpec::Char('o'),
        true,
        true,
        false,
        Shortcut::ToggleCamera,
    ),
    bound(
        "Ctrl+Shift+E",
        "In a call: share your screen, or stop sharing",
        KeySpec::Char('e'),
        true,
        true,
        false,
        Shortcut::ToggleShare,
    ),
    bound(
        "Ctrl+Shift+A",
        "While a call rings: accept it",
        KeySpec::Char('a'),
        true,
        true,
        false,
        Shortcut::AcceptRing,
    ),
    bound(
        "Ctrl+Shift+X",
        "While a call rings: decline it",
        KeySpec::Char('x'),
        true,
        true,
        false,
        Shortcut::DeclineRing,
    ),
    bound(
        "Ctrl+=",
        "Make the text larger",
        KeySpec::Char('='),
        true,
        false,
        false,
        Shortcut::ZoomIn,
    ),
    bound(
        "Ctrl+-",
        "Make the text smaller",
        KeySpec::Char('-'),
        true,
        false,
        false,
        Shortcut::ZoomOut,
    ),
    bound(
        "Ctrl+0",
        "Reset the text size",
        KeySpec::Char('0'),
        true,
        false,
        false,
        Shortcut::ZoomReset,
    ),
    bound(
        "Tab",
        "Move to the next field",
        KeySpec::Named(Named::Tab),
        false,
        false,
        false,
        Shortcut::FocusNext,
    ),
    bound(
        "Shift+Tab",
        "Move to the previous field",
        KeySpec::Named(Named::Tab),
        false,
        true,
        false,
        Shortcut::FocusPrevious,
    ),
    bound(
        "Esc",
        "Close the open dialog, panel, Settings or the switcher",
        KeySpec::Named(Named::Escape),
        false,
        false,
        false,
        Shortcut::Escape,
    ),
    bound(
        "Down",
        "In the switcher: highlight the next room",
        KeySpec::Named(Named::ArrowDown),
        false,
        false,
        false,
        Shortcut::SwitcherNext,
    ),
    bound(
        "Up",
        "In the switcher: highlight the previous room",
        KeySpec::Named(Named::ArrowUp),
        false,
        false,
        false,
        Shortcut::SwitcherPrevious,
    ),
    widget("Enter", "Send the message (in the switcher: open the room)"),
    widget("Shift+Enter", "New line in the message"),
];

/// With the default keys of `platform`. `key` has the modifiers applied.
pub fn shortcut_for(key: &Key, modifiers: Modifiers, platform: Platform) -> Option<Shortcut> {
    crate::keymap::Keymap::new(platform).shortcut_for(key, modifiers)
}

/// Where a key was pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    /// A widget used the key already (the composer's bindings, a field's cursor
    /// keys).
    pub captured: bool,
    pub switcher_open: bool,
    /// The composer's suggestion list is open (Tab picks there).
    pub suggestions_open: bool,
}

/// Esc always counts: text fields take it to drop their focus, which must not keep
/// an overlay open. The switcher's arrows count only while it is open, so the
/// composer keeps Up and Down. A chord the composer took is not taken again here.
pub fn accepts(shortcut: Shortcut, context: Context) -> bool {
    match shortcut {
        Shortcut::Escape => true,
        Shortcut::SwitcherNext | Shortcut::SwitcherPrevious => context.switcher_open,
        Shortcut::FocusNext | Shortcut::FocusPrevious => {
            !context.captured && !context.suggestions_open
        }
        _ => !context.captured,
    }
}

/// Whether the composer takes `shortcut` through its key binding, so the editor
/// neither inserts a character nor moves its cursor for it.
pub const fn composer_takes(shortcut: Shortcut) -> bool {
    matches!(
        shortcut,
        Shortcut::Settings
            | Shortcut::Attach
            | Shortcut::Switcher
            | Shortcut::ToggleRoomList
            | Shortcut::NextRoom
            | Shortcut::PreviousRoom
            | Shortcut::NextUnread
            | Shortcut::PreviousUnread
            | Shortcut::ToggleMute
            | Shortcut::ToggleDeafen
            | Shortcut::ToggleCamera
            | Shortcut::ToggleShare
            | Shortcut::AcceptRing
            | Shortcut::DeclineRing
            | Shortcut::ZoomIn
            | Shortcut::ZoomOut
            | Shortcut::ZoomReset
    )
}

/// [`event_message_in`] with the default keys.
pub fn event_message(event: &iced::Event, captured: bool) -> Option<Message> {
    event_message_in(&crate::keymap::Keymap::default(), event, captured)
}

/// The message for a window event, if it is a shortcut of `keymap`. A held chord
/// must not answer the next ring that takes the card. A held Esc must not peel off
/// one layer after another, nor cancel a verification request never seen.
pub fn event_message_in(
    keymap: &crate::keymap::Keymap,
    event: &iced::Event,
    captured: bool,
) -> Option<Message> {
    use iced::keyboard::Event;
    match event {
        iced::Event::Keyboard(Event::KeyPressed {
            modified_key,
            modifiers,
            repeat,
            ..
        }) => {
            let shortcut = keymap.shortcut_for(modified_key, *modifiers)?;
            if *repeat && matches!(shortcut, Shortcut::AcceptRing | Shortcut::DeclineRing) {
                return None;
            }
            if *repeat && shortcut == Shortcut::Escape {
                return None;
            }
            Some(Message::Shortcut { shortcut, captured })
        }
        iced::Event::Keyboard(Event::KeyReleased { key, .. }) => {
            use iced::keyboard::key::Named;
            let rings: Vec<_> = [Shortcut::AcceptRing, Shortcut::DeclineRing]
                .into_iter()
                .filter_map(|shortcut| keymap.effective(shortcut))
                .collect();
            let modifier = match key {
                Key::Named(Named::Control | Named::Shift | Named::Super | Named::Meta) => true,
                // Alt counts only when a ring chord uses it.
                Key::Named(Named::Alt) => rings.iter().any(|chord| chord.alt),
                _ => false,
            };
            let part = modifier || rings.iter().any(|chord| chord.is_key(key));
            part.then_some(Message::RingChordReleased)
        }
        _ => None,
    }
}

/// For the next-unread shortcut.
fn is_unread(room: &RoomSummary) -> bool {
    room.unread_messages > 0
        || room.unread_notifications > 0
        || room.unread_mentions > 0
        || room.highlights > 0
        || room.marked_unread
}

/// The next (or previous) room in `rooms`, wrapping at the ends. Spaces and
/// invitations have no timeline and are skipped. With nothing selected, forward
/// starts at the first room and backward at the last. The selected room is the
/// answer only when it is the sole candidate.
pub fn room_after(
    rooms: &[RoomSummary],
    selected: Option<&RoomId>,
    forward: bool,
    only_unread: bool,
) -> Option<RoomId> {
    let usable = |room: &RoomSummary| !room.is_space && !room.is_invite;
    let len = rooms.len();
    let start = selected.and_then(|id| rooms.iter().position(|room| room.id == *id));
    for offset in 1..=len {
        let at = match (start, forward) {
            (Some(start), true) => (start + offset) % len,
            (Some(start), false) => (start + len - offset % len) % len,
            (None, true) => offset - 1,
            (None, false) => len - offset,
        };
        let room = &rooms[at];
        if usable(room) && (!only_unread || is_unread(room)) {
            return Some(room.id.clone());
        }
    }
    None
}

impl App {
    /// Whether something covers the main view, so the room shortcuts wait and the
    /// composer takes no key: Enter must not send the draft behind a dialog.
    pub fn any_overlay_open(&self) -> bool {
        self.switcher.open
            || self.calls.card().is_some()
            || self.uploads.dialog.is_some()
            || self.media.viewer.is_some()
            || self.settings_ui.open
            || self.rooms_ui.overlay_open()
            || self.sessions.open
            || self.sessions.logout_warning
            || self.verification.is_some()
            || self.security.visible() != crate::security::Visible::Nothing
    }

    /// Does nothing while a Settings page waits for a key, or for an Esc that the
    /// composer or a message text selection used already.
    pub(crate) fn on_shortcut(&mut self, shortcut: Shortcut, captured: bool) -> Task<Message> {
        let context = Context {
            captured,
            switcher_open: self.switcher.open,
            suggestions_open: self.composer.suggestions.is_open(),
        };
        let spent = std::mem::take(&mut self.escape_spent);
        if self.audio_ui.capturing || self.shortcuts_ui.capturing.is_some() {
            return Task::none();
        }
        if !accepts(shortcut, context) {
            return Task::none();
        }
        if spent && shortcut == Shortcut::Escape && captured {
            return Task::none();
        }
        match shortcut {
            Shortcut::Settings => self.update(Message::Settings(SettingsMessage::Open)),
            Shortcut::Attach => self.update(Message::AttachRequested),
            Shortcut::Switcher => self.open_switcher(),
            Shortcut::ToggleRoomList if self.screen != Screen::Main => Task::none(),
            Shortcut::ToggleRoomList => {
                let next = match self.ui_settings.room_list {
                    RoomListChoice::Expanded => RoomListChoice::Rail,
                    RoomListChoice::Rail => RoomListChoice::Expanded,
                };
                self.update(Message::Settings(SettingsMessage::RoomList(next)))
            }
            Shortcut::NextRoom => self.step_room(true, false),
            Shortcut::PreviousRoom => self.step_room(false, false),
            Shortcut::NextUnread => self.step_room(true, true),
            Shortcut::PreviousUnread => self.step_room(false, true),
            Shortcut::FocusNext => iced::widget::operation::focus_next(),
            Shortcut::FocusPrevious => iced::widget::operation::focus_previous(),
            Shortcut::Escape => self.on_escape(captured),
            Shortcut::SwitcherNext => self.on_switcher(SwitcherMessage::Next),
            Shortcut::SwitcherPrevious => self.on_switcher(SwitcherMessage::Previous),
            // Only in a call; they work over dialogs too, as a call goes on behind
            // them.
            Shortcut::ToggleMute
            | Shortcut::ToggleDeafen
            | Shortcut::ToggleCamera
            | Shortcut::ToggleShare
                if self.screen != Screen::Main || self.calls.call.is_none() =>
            {
                Task::none()
            }
            // Only while the incoming-call card shows and has armed.
            Shortcut::AcceptRing | Shortcut::DeclineRing => {
                // The chord goes down once: its repeats (the composer forwards them
                // as presses) never answer, not even the next ring that takes the
                // card.
                if std::mem::replace(&mut self.calls.chord_held, true) {
                    return Task::none();
                }
                let Some(room) = self
                    .calls
                    .live_card()
                    .filter(|_| self.screen == Screen::Main)
                    .map(|ring| ring.room_id.clone())
                else {
                    return Task::none();
                };
                self.update(Message::Call(if shortcut == Shortcut::AcceptRing {
                    CallMessage::Accept(room)
                } else {
                    CallMessage::Decline(room)
                }))
            }
            Shortcut::ZoomIn => self.update(Message::Settings(SettingsMessage::Zoom(Zoom::In))),
            Shortcut::ZoomOut => self.update(Message::Settings(SettingsMessage::Zoom(Zoom::Out))),
            Shortcut::ZoomReset => {
                self.update(Message::Settings(SettingsMessage::Zoom(Zoom::Reset)))
            }
            Shortcut::ToggleMute => self.update(Message::Call(CallMessage::ToggleMute)),
            Shortcut::ToggleDeafen => self.update(Message::Call(CallMessage::ToggleDeafen)),
            Shortcut::ToggleCamera => self.update(Message::Video(VideoMessage::ToggleCamera)),
            Shortcut::ToggleShare => self.update(Message::Video(VideoMessage::ToggleShare)),
        }
    }

    fn step_room(&mut self, forward: bool, only_unread: bool) -> Task<Message> {
        if self.screen != Screen::Main || self.any_overlay_open() {
            return Task::none();
        }
        match room_after(
            &self.rooms_as_drawn(),
            self.selected.as_ref(),
            forward,
            only_unread,
        ) {
            Some(id) if self.selected.as_ref() != Some(&id) => self.update(Message::SelectRoom(id)),
            _ => Task::none(),
        }
    }

    /// Closes the topmost thing, one per press, in the drawing order of `App::view`.
    /// Esc only ever cancels or closes: it never confirms, accepts or shares.
    ///
    /// `from_field` is set when a text field used the key to drop its focus: the
    /// composer was not the target then, so its reply and edit stay.
    pub(crate) fn on_escape(&mut self, from_field: bool) -> Task<Message> {
        if self.screen == Screen::Main && self.calls.card().is_some() {
            return self.update(Message::Call(CallMessage::HideRing));
        }
        if let Some(model) = &self.verification {
            let message = if model.is_over() {
                VerificationMessage::Close
            } else {
                VerificationMessage::Cancel
            };
            return self.update(Message::Verification(message));
        }
        if self.switcher.open {
            return self.close_switcher();
        }
        if self.uploads.dialog.is_some() {
            return self.update(Message::UploadCancelled);
        }
        if self.media.viewer.is_some() {
            return self.update(Message::ViewerClosed);
        }
        if self.settings_ui.open {
            return self.update(Message::Settings(SettingsMessage::Close));
        }
        if self.rooms_ui.overlay_open() {
            return self.update(Message::Rooms(crate::rooms::RoomsMessage::Escape));
        }
        // A question in the Info tab is cancelled before the panel closes.
        if self.rooms_ui.question_open() {
            return self.update(Message::Rooms(crate::rooms::RoomsMessage::Escape));
        }
        // The share picker and the full-screen view are drawn over the main view and
        // its security screens, under the room dialogs.
        if self.calls.video.picker.is_some() {
            return self.update(Message::Video(VideoMessage::CancelShare));
        }
        if self.calls.video.fullscreen.is_some() {
            return self.update(Message::Video(VideoMessage::ExitFullscreen));
        }
        // A security screen is drawn over the Sessions card (and hides it), so it
        // takes the key first.
        if let Some(task) = self.security_escape() {
            return task;
        }
        if let Some(task) = self.sessions_escape() {
            return task;
        }
        if !from_field && self.composer_has_escape_work() {
            return self.update(Message::ComposerKey(crate::composer::ComposerKey::Escape));
        }
        // In a window too narrow for both panels, the one that waits is not on screen
        // and keeps its turn.
        let layout = self.pane_layout();
        if layout.room_panel {
            return self.update(Message::RoomPanel(RoomPanelMessage::Close));
        }
        if layout.call {
            return self.update(Message::Call(CallMessage::TogglePanel));
        }
        Task::none()
    }

    /// `None` when neither the logout warning nor the Sessions card is open. While the
    /// password is on its way the prompt cannot be cancelled, and the key is swallowed.
    fn sessions_escape(&mut self) -> Option<Task<Message>> {
        let message = if self.sessions.logout_warning {
            SessionsMessage::LogoutCancelled
        } else if !self.sessions.open {
            return None;
        } else if let Some(prompt) = &self.sessions.reauth {
            if prompt.waiting {
                return Some(Task::none());
            }
            SessionsMessage::ReauthCancelled
        } else if self.sessions.confirm.is_some() {
            SessionsMessage::SignOutCancelled
        } else if self.sessions.rename.is_some() {
            SessionsMessage::RenameCancelled
        } else {
            SessionsMessage::Close
        };
        Some(self.update(Message::Sessions(message)))
    }

    pub(crate) fn composer_has_escape_work(&self) -> bool {
        self.composer.suggestions.is_open()
            || !matches!(self.composer.mode, crate::composer::Mode::Normal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn named(n: Named) -> Key {
        Key::Named(n)
    }

    const CTRL: Modifiers = Modifiers::CTRL;
    const LOGO: Modifiers = Modifiers::LOGO;

    #[test]
    fn ctrl_chords_on_linux_and_cmd_chords_on_macos() {
        use Platform::{Mac, Other};
        let table = [
            ("k", Shortcut::Switcher),
            ("K", Shortcut::Switcher),
            ("u", Shortcut::Attach),
            (",", Shortcut::Settings),
            ("b", Shortcut::ToggleRoomList),
        ];
        for (key, shortcut) in table {
            assert_eq!(shortcut_for(&ch(key), CTRL, Other), Some(shortcut), "{key}");
            assert_eq!(shortcut_for(&ch(key), LOGO, Mac), Some(shortcut), "{key}");
            // The other platform's modifier is an ordinary key press.
            assert_eq!(shortcut_for(&ch(key), LOGO, Other), None, "{key}");
            assert_eq!(shortcut_for(&ch(key), CTRL, Mac), None, "{key}");
            assert_eq!(shortcut_for(&ch(key), Modifiers::empty(), Other), None);
            assert_eq!(shortcut_for(&ch(key), CTRL | Modifiers::ALT, Other), None);
            assert_eq!(shortcut_for(&ch(key), CTRL | LOGO, Other), None);
        }
        assert_eq!(shortcut_for(&ch("j"), CTRL, Other), None);
    }

    #[test]
    fn alt_arrows_switch_rooms_and_ctrl_shift_arrows_find_unread() {
        let up = named(Named::ArrowUp);
        let down = named(Named::ArrowDown);
        let other = Platform::Other;
        assert_eq!(
            shortcut_for(&up, Modifiers::ALT, other),
            Some(Shortcut::PreviousRoom)
        );
        assert_eq!(
            shortcut_for(&down, Modifiers::ALT, other),
            Some(Shortcut::NextRoom)
        );
        assert_eq!(
            shortcut_for(&up, CTRL | Modifiers::SHIFT, other),
            Some(Shortcut::PreviousUnread)
        );
        assert_eq!(
            shortcut_for(&down, CTRL | Modifiers::SHIFT, other),
            Some(Shortcut::NextUnread)
        );
        assert_eq!(
            shortcut_for(&down, LOGO | Modifiers::SHIFT, Platform::Mac),
            Some(Shortcut::NextUnread)
        );
        // Shift+Up selects text, Ctrl+Up is the editor's: neither is a shortcut.
        assert_eq!(shortcut_for(&up, Modifiers::SHIFT, other), None);
        assert_eq!(shortcut_for(&up, CTRL, other), None);
        assert_eq!(
            shortcut_for(&up, Modifiers::ALT | Modifiers::SHIFT, other),
            None
        );
    }

    #[test]
    fn escape_and_tab() {
        let other = Platform::Other;
        let none = Modifiers::empty();
        assert_eq!(
            shortcut_for(&named(Named::Escape), none, other),
            Some(Shortcut::Escape)
        );
        assert_eq!(shortcut_for(&named(Named::Escape), CTRL, other), None);
        assert_eq!(
            shortcut_for(&named(Named::Tab), none, other),
            Some(Shortcut::FocusNext)
        );
        assert_eq!(
            shortcut_for(&named(Named::Tab), Modifiers::SHIFT, other),
            Some(Shortcut::FocusPrevious)
        );
        assert_eq!(shortcut_for(&named(Named::Tab), CTRL, other), None);
    }

    fn key_event(key: Key, modifiers: Modifiers) -> iced::Event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    }

    #[test]
    fn window_key_events_become_shortcut_messages_with_the_captured_flag() {
        let ctrl_comma = key_event(ch(","), Modifiers::COMMAND);
        assert!(matches!(
            event_message(&ctrl_comma, false),
            Some(Message::Shortcut {
                shortcut: Shortcut::Settings,
                captured: false
            })
        ));
        assert!(matches!(
            event_message(&ctrl_comma, true),
            Some(Message::Shortcut {
                shortcut: Shortcut::Settings,
                captured: true
            })
        ));
        assert!(event_message(&key_event(ch(","), Modifiers::empty()), false).is_none());
        assert!(event_message(&key_event(ch("."), Modifiers::COMMAND), false).is_none());
        let released = iced::Event::Window(iced::window::Event::Focused);
        assert!(event_message(&released, false).is_none());
    }

    #[test]
    fn settings_lists_every_bound_shortcut_and_the_widget_keys() {
        for want in [
            "Ctrl+K", "Ctrl+,", "Ctrl+U", "Ctrl+B", "Alt+Down", "Esc", "Enter",
        ] {
            assert!(SHORTCUTS.iter().any(|row| row.keys == want), "{want}");
        }
    }

    fn context(captured: bool, switcher_open: bool, suggestions_open: bool) -> Context {
        Context {
            captured,
            switcher_open,
            suggestions_open,
        }
    }

    #[test]
    fn the_composer_keeps_its_own_keys() {
        let none = Modifiers::empty();
        let other = Platform::Other;
        // Enter and Shift+Enter are never shortcuts.
        assert_eq!(shortcut_for(&named(Named::Enter), none, other), None);
        assert_eq!(
            shortcut_for(&named(Named::Enter), Modifiers::SHIFT, other),
            None
        );
        // Up (edit the last message, move the cursor) and Down belong to the
        // composer unless the switcher is open.
        for key in [Named::ArrowUp, Named::ArrowDown] {
            let shortcut = shortcut_for(&named(key), none, other).expect("switcher arrow");
            for captured in [false, true] {
                assert!(!accepts(shortcut, context(captured, false, false)));
                assert!(!accepts(shortcut, context(captured, false, true)));
            }
            assert!(accepts(shortcut, context(false, true, false)));
        }
        // Tab picks a suggestion: the editor takes it, and with the list
        // open the app does not move the focus either.
        let tab = Shortcut::FocusNext;
        assert!(!accepts(tab, context(true, false, true)));
        assert!(!accepts(tab, context(false, false, true)));
        assert!(!accepts(tab, context(true, false, false)));
        assert!(accepts(tab, context(false, false, false)));
        // Esc is the app's even when a field used it (it drops its focus).
        assert!(accepts(Shortcut::Escape, context(true, false, true)));
        // A chord is taken once: by the composer's binding or here.
        assert!(accepts(Shortcut::Switcher, context(false, false, true)));
        assert!(!accepts(Shortcut::Switcher, context(true, false, false)));
    }

    #[test]
    fn the_composer_takes_the_chords_but_not_escape_tab_or_arrows() {
        for row in SHORTCUTS {
            let Some((_, shortcut)) = row.bound else {
                continue;
            };
            let expected = !matches!(
                shortcut,
                Shortcut::Escape
                    | Shortcut::FocusNext
                    | Shortcut::FocusPrevious
                    | Shortcut::SwitcherNext
                    | Shortcut::SwitcherPrevious
            );
            assert_eq!(composer_takes(shortcut), expected, "{shortcut:?}");
        }
    }

    #[test]
    fn every_row_is_found_by_its_own_label() {
        // The label is what Settings shows: it must name the keys that match.
        for row in SHORTCUTS {
            let Some((trigger, shortcut)) = row.bound else {
                continue;
            };
            let mut modifiers = Modifiers::empty();
            let label = row.keys;
            if label.contains("Ctrl+") {
                assert!(trigger.command, "{label}");
                modifiers |= CTRL;
            } else {
                assert!(!trigger.command, "{label}");
            }
            assert_eq!(label.contains("Shift+"), trigger.shift, "{label}");
            if trigger.shift {
                modifiers |= Modifiers::SHIFT;
            }
            assert_eq!(label.contains("Alt+"), trigger.alt, "{label}");
            if trigger.alt {
                modifiers |= Modifiers::ALT;
            }
            let key = match trigger.key {
                KeySpec::Char(c) => ch(&c.to_string()),
                KeySpec::Named(n) => named(n),
            };
            assert_eq!(
                shortcut_for(&key, modifiers, Platform::Other),
                Some(shortcut),
                "{label}"
            );
        }
    }

    #[test]
    fn keys_are_listed_once() {
        for (i, a) in SHORTCUTS.iter().enumerate() {
            for b in &SHORTCUTS[i + 1..] {
                assert_ne!(a.keys, b.keys);
                if let (Some((ta, _)), Some((tb, _))) = (a.bound, b.bound) {
                    assert_ne!(ta, tb, "{} and {}", a.keys, b.keys);
                }
            }
        }
    }

    fn char_event(c: &str, modifiers: Modifiers, repeat: bool) -> iced::Event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: ch(c),
            modified_key: ch(c),
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat,
        })
    }

    fn release_event(key: Key) -> iced::Event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyReleased {
            key: key.clone(),
            modified_key: key,
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
        })
    }

    #[test]
    fn a_held_escape_acts_once() {
        let esc = |repeat: bool| {
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: Key::Named(iced::keyboard::key::Named::Escape),
                modified_key: Key::Named(iced::keyboard::key::Named::Escape),
                physical_key: iced::keyboard::key::Physical::Unidentified(
                    iced::keyboard::key::NativeCode::Unidentified,
                ),
                location: iced::keyboard::Location::Standard,
                modifiers: Modifiers::empty(),
                text: None,
                repeat,
            })
        };
        assert!(matches!(
            event_message(&esc(false), false),
            Some(Message::Shortcut {
                shortcut: Shortcut::Escape,
                ..
            })
        ));
        assert!(event_message(&esc(true), false).is_none());
        assert!(event_message(&esc(true), true).is_none());
    }

    #[test]
    fn a_held_ring_chord_repeats_nothing_but_other_shortcuts_still_repeat() {
        let chord = Modifiers::COMMAND | Modifiers::SHIFT;
        for letter in ["a", "x", "A", "X"] {
            assert!(
                matches!(
                    event_message(&char_event(letter, chord, false), false),
                    Some(Message::Shortcut { .. })
                ),
                "{letter}: the first press"
            );
            assert!(
                event_message(&char_event(letter, chord, true), false).is_none(),
                "{letter}: an auto-repeat answers nothing"
            );
        }
        assert!(
            matches!(
                event_message(&char_event("m", chord, true), false),
                Some(Message::Shortcut {
                    shortcut: Shortcut::ToggleMute,
                    ..
                })
            ),
            "a repeat of another shortcut is unchanged"
        );
    }

    #[test]
    fn a_rebound_chord_fires_and_the_old_one_does_not() {
        use crate::keymap::{Chord, Keymap};
        let mut keymap = Keymap::default();
        keymap
            .set(Shortcut::Switcher, "Alt+j".parse::<Chord>().expect("chord"))
            .expect("free");
        keymap.clear(Shortcut::Settings).expect("rebindable");
        assert!(matches!(
            event_message_in(&keymap, &key_event(ch("j"), Modifiers::ALT), false),
            Some(Message::Shortcut {
                shortcut: Shortcut::Switcher,
                captured: false
            })
        ));
        assert!(
            event_message_in(&keymap, &key_event(ch("k"), Modifiers::COMMAND), false).is_none()
        );
        assert!(
            event_message_in(&keymap, &key_event(ch(","), Modifiers::COMMAND), false).is_none()
        );
        // The rows nobody changed keep their keys.
        assert!(matches!(
            event_message_in(&keymap, &key_event(ch("u"), Modifiers::COMMAND), false),
            Some(Message::Shortcut {
                shortcut: Shortcut::Attach,
                ..
            })
        ));
    }

    #[test]
    fn letting_go_of_a_rebound_ring_chord_is_a_message() {
        use crate::keymap::{Chord, Keymap};
        let mut keymap = Keymap::default();
        keymap
            .set(
                Shortcut::DeclineRing,
                "Alt+Shift+q".parse::<Chord>().expect("chord"),
            )
            .expect("free");
        for key in [ch("q"), ch("a"), named(Named::Alt), named(Named::Shift)] {
            assert!(
                matches!(
                    event_message_in(&keymap, &release_event(key.clone()), false),
                    Some(Message::RingChordReleased)
                ),
                "{key:?}"
            );
        }
        // X is no ring key any more.
        assert!(event_message_in(&keymap, &release_event(ch("x")), false).is_none());
        // A cleared ring chord has no key to let go of.
        keymap.clear(Shortcut::DeclineRing).expect("rebindable");
        assert!(event_message_in(&keymap, &release_event(ch("q")), false).is_none());
        assert!(event_message_in(&keymap, &release_event(named(Named::Alt)), false).is_none());
    }

    #[test]
    fn letting_go_of_the_chord_is_a_message() {
        for key in [
            ch("a"),
            ch("X"),
            named(Named::Control),
            named(Named::Shift),
            named(Named::Super),
        ] {
            assert!(
                matches!(
                    event_message(&release_event(key.clone()), false),
                    Some(Message::RingChordReleased)
                ),
                "{key:?}"
            );
        }
        for key in [ch("q"), named(Named::Enter), named(Named::Alt)] {
            assert!(event_message(&release_event(key.clone()), false).is_none());
        }
    }

    /// The key labels the keyboard map of `docs/accessibility.md` lists: the
    /// first cell of every table row, split at " / ", without a trailing
    /// "(...)" note.
    fn documented_labels(doc: &str) -> Vec<String> {
        let mut labels = Vec::new();
        for line in doc.lines().filter(|l| l.starts_with('|')) {
            let cell = line.trim_matches('|').split('|').next().unwrap_or("");
            let cell = cell.split(" (").next().unwrap_or("");
            labels.extend(cell.split(" / ").map(|k| k.trim().to_owned()));
        }
        labels
    }

    /// Every `SHORTCUTS` label that the document's table does not list.
    fn undocumented(doc: &str) -> Vec<&'static str> {
        let listed = documented_labels(doc);
        SHORTCUTS
            .iter()
            .map(|row| row.keys)
            .filter(|keys| !listed.iter().any(|l| l == keys))
            .collect()
    }

    fn accessibility_doc() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/accessibility.md");
        std::fs::read_to_string(path).expect("docs/accessibility.md is readable")
    }

    #[test]
    fn accessibility_doc_lists_every_shortcut() {
        let missing = undocumented(&accessibility_doc());
        assert!(
            missing.is_empty(),
            "docs/accessibility.md does not list: {missing:?}"
        );
    }

    /// The check itself fails when a row is taken out of the document.
    #[test]
    fn the_accessibility_check_notices_a_removed_row() {
        let doc = accessibility_doc();
        for row in SHORTCUTS {
            let mutated: String = doc
                .lines()
                .map(|line| {
                    let first = line.trim_matches('|').split('|').next().unwrap_or("");
                    let listed = line.starts_with('|')
                        && first
                            .split(" (")
                            .next()
                            .unwrap_or("")
                            .split(" / ")
                            .any(|k| k.trim() == row.keys);
                    if listed {
                        // Drop the label but keep the line, as a rename would.
                        line.replace(row.keys, "?")
                    } else {
                        line.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                undocumented(&mutated).contains(&row.keys),
                "removing {} went unnoticed",
                row.keys
            );
        }
    }
}

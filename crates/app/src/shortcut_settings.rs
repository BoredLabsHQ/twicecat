//! Settings → Keyboard. While a row waits for its new keys the window listener
//! sends every key press here and no shortcut acts. Nothing here logs a key.

use iced::Task;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::keymap::{Chord, Keymap, Refusal, SetError};
use crate::keys::Shortcut;
use crate::settings::SettingsPage;
use crate::state::{App, Message};

pub const PAGE_HINT: &str = "Press a shortcut's keys to give it new ones. Changes are saved on \
     this device.";

pub const CAPTURING_WORDS: &str = "Press keys\u{2026}";

pub const CAPTURING_HINT: &str = "Press the new keys together: a key with Ctrl, Alt or Super \
     (Cmd on macOS), or a function key. Esc cancels.";

pub const RESERVED_NOTE: &str = "Those keys are kept for typing, editing and moving around. \
     Try others, or Esc.";

pub const NEEDS_MODIFIER_NOTE: &str = "Hold Ctrl, Alt or Super (Cmd on macOS) with the key, so \
     typing never sets it off. Try again, or Esc.";

pub const UNSUPPORTED_NOTE: &str = "That key cannot be used for a shortcut. Try another, or Esc.";

/// Shown when saved shortcuts were dropped at load.
pub const DROPPED_NOTE: &str = "Some saved shortcuts could not be used and were reset to their \
     default keys.";

/// Shown for a cleared shortcut.
pub const NO_KEYS: &str = "None";

#[derive(Debug, Clone)]
pub enum ShortcutsMessage {
    /// Wait for this row's new keys.
    Change(Shortcut),
    CancelCapture,
    /// A key press while a row waits (from the window listener).
    Captured {
        /// Iced's `modified_key`.
        key: Key,
        modifiers: Modifiers,
    },
    Reset(Shortcut),
    /// Leave the row with no keys at all.
    Clear(Shortcut),
    ResetAll,
    /// Take the keys another shortcut has, which gets this one's old keys.
    Swap,
    CancelSwap,
}

/// Keys the user picked that another shortcut has: the question asks to swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict {
    /// The row being changed.
    pub shortcut: Shortcut,
    pub chord: Chord,
    /// The shortcut that has the keys now.
    pub other: Shortcut,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ShortcutsUi {
    /// The row waiting for its new keys.
    pub capturing: Option<Shortcut>,
    /// Why the last keys pressed were refused.
    pub note: Option<&'static str>,
    pub conflict: Option<Conflict>,
}

/// `None` for anything but a key press that is not a repeat.
pub fn capture_message(event: &iced::Event) -> Option<Message> {
    let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
        modified_key,
        modifiers,
        repeat: false,
        ..
    }) = event
    else {
        return None;
    };
    Some(Message::Shortcuts(ShortcutsMessage::Captured {
        key: modified_key.clone(),
        modifiers: *modifiers,
    }))
}

pub const fn refusal_note(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Reserved => RESERVED_NOTE,
        Refusal::NeedsModifier => NEEDS_MODIFIER_NOTE,
        Refusal::Unsupported => UNSUPPORTED_NOTE,
    }
}

pub fn action_of(shortcut: Shortcut) -> &'static str {
    crate::keys::SHORTCUTS
        .iter()
        .find(|row| row.bound.is_some_and(|(_, bound)| bound == shortcut))
        .map_or("", |row| row.action)
}

/// Plain Esc cancels the wait.
fn is_plain_escape(key: &Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Named(Named::Escape))
        && !modifiers.control()
        && !modifiers.alt()
        && !modifiers.shift()
        && !modifiers.logo()
}

impl App {
    fn keyboard_page_shown(&self) -> bool {
        self.settings_ui.open && self.settings_ui.page == SettingsPage::Keyboard
    }

    /// Also drops the page's question and note.
    pub(crate) fn stop_shortcut_capture(&mut self) {
        self.shortcuts_ui = ShortcutsUi::default();
    }

    /// Saves `keymap` and drops the load notice: the user has changed the list since.
    fn change_keymap(&mut self, keymap: Keymap) -> Task<Message> {
        self.keymap_dropped = 0;
        self.set_keymap(keymap)
    }

    /// Saves the chord, or asks to swap, or shows why it was refused.
    fn try_chord(&mut self, shortcut: Shortcut, chord: Chord) -> Task<Message> {
        let mut next = self.keymap.clone();
        match next.set(shortcut, chord) {
            Ok(()) => {
                self.stop_shortcut_capture();
                if next == self.keymap {
                    Task::none()
                } else {
                    self.change_keymap(next)
                }
            }
            Err(SetError::Taken(other)) => {
                self.shortcuts_ui = ShortcutsUi {
                    capturing: None,
                    note: None,
                    conflict: Some(Conflict {
                        shortcut,
                        chord,
                        other,
                    }),
                };
                Task::none()
            }
            Err(SetError::Refused(refusal)) => {
                self.shortcuts_ui.note = Some(refusal_note(refusal));
                Task::none()
            }
            Err(SetError::NotRebindable) => {
                self.stop_shortcut_capture();
                Task::none()
            }
        }
    }

    pub(crate) fn on_shortcuts(&mut self, message: ShortcutsMessage) -> Task<Message> {
        use ShortcutsMessage as M;
        if !self.keyboard_page_shown() {
            self.stop_shortcut_capture();
            return Task::none();
        }
        match message {
            M::Change(shortcut) => {
                if !shortcut.rebindable() {
                    return Task::none();
                }
                // The page takes the keyboard: a ring chord's release may go unseen,
                // so its latch must not outlive the wait.
                self.calls.chord_held = false;
                self.stop_capture();
                self.shortcuts_ui = ShortcutsUi {
                    capturing: Some(shortcut),
                    note: None,
                    conflict: None,
                };
                Task::none()
            }
            M::CancelCapture | M::CancelSwap => {
                self.stop_shortcut_capture();
                Task::none()
            }
            M::Captured { key, modifiers } => {
                let Some(shortcut) = self.shortcuts_ui.capturing else {
                    return Task::none();
                };
                if is_plain_escape(&key, modifiers) {
                    self.stop_shortcut_capture();
                    return Task::none();
                }
                match Chord::from_press(&key, modifiers) {
                    // A modifier alone: keep waiting for the key.
                    None => Task::none(),
                    Some(Err(refusal)) => {
                        self.shortcuts_ui.note = Some(refusal_note(refusal));
                        Task::none()
                    }
                    Some(Ok(chord)) => self.try_chord(shortcut, chord),
                }
            }
            M::Reset(shortcut) => {
                self.stop_shortcut_capture();
                let Some(chord) = self.keymap.default_chord(shortcut) else {
                    return Task::none();
                };
                self.try_chord(shortcut, chord)
            }
            M::Clear(shortcut) => {
                self.stop_shortcut_capture();
                let mut next = self.keymap.clone();
                if next.clear(shortcut).is_err() || next == self.keymap {
                    return Task::none();
                }
                self.change_keymap(next)
            }
            M::ResetAll => {
                self.stop_shortcut_capture();
                if self.keymap.is_default() && self.keymap_dropped == 0 {
                    return Task::none();
                }
                let mut next = self.keymap.clone();
                next.reset_all();
                self.change_keymap(next)
            }
            M::Swap => {
                let Some(conflict) = self.shortcuts_ui.conflict.take() else {
                    return Task::none();
                };
                self.stop_shortcut_capture();
                let mut next = self.keymap.clone();
                match next.swap(conflict.shortcut, conflict.chord) {
                    Ok(()) => self.change_keymap(next),
                    Err(_) => Task::none(),
                }
            }
        }
    }
}

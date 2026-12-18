//! Settings → Keyboard: changing the keyboard shortcuts (issue #96, plan
//! `docs/plans/rebind-shortcuts.md`, Task 4).
//!
//! Pressing a row's keys button waits for the next key press, as
//! push-to-talk's **Set key…** does: while it waits the window listener
//! sends every key press here and no shortcut acts. A chord another shortcut
//! has asks to **Swap** or **Cancel**; a refused chord says why and keeps
//! waiting. Every change goes
//! through [`crate::keymap::Keymap`], so two shortcuts never share keys, and
//! is saved at once with the other local settings.
//!
//! Nothing here logs a key.

use iced::Task;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::keymap::{Chord, Keymap, Refusal, SetError};
use crate::keys::Shortcut;
use crate::settings::SettingsPage;
use crate::state::{App, Message};

/// The line at the top of the Keyboard page.
pub const PAGE_HINT: &str = "Press a shortcut's keys to give it new ones. Changes are saved on \
     this device.";

/// What a row shows while it waits for the keys.
pub const CAPTURING_WORDS: &str = "Press keys\u{2026}";

/// The words under a row while it waits.
pub const CAPTURING_HINT: &str = "Press the new keys together: a key with Ctrl, Alt or Super \
     (Cmd on macOS), or a function key. Esc cancels.";

/// Why the keys pressed were refused: a widget or the system owns them.
pub const RESERVED_NOTE: &str = "Those keys are kept for typing, editing and moving around. \
     Try others, or Esc.";

/// Why the keys pressed were refused: no Ctrl, Alt or Super.
pub const NEEDS_MODIFIER_NOTE: &str = "Hold Ctrl, Alt or Super (Cmd on macOS) with the key, so \
     typing never sets it off. Try again, or Esc.";

/// Why the key pressed was refused: a chord cannot name it.
pub const UNSUPPORTED_NOTE: &str = "That key cannot be used for a shortcut. Try another, or Esc.";

/// Shown once at the top of the page when saved shortcuts were dropped at
/// load.
pub const DROPPED_NOTE: &str = "Some saved shortcuts could not be used and were reset to their \
     default keys.";

/// What a row shows for a cleared shortcut.
pub const NO_KEYS: &str = "None";

/// A control of the Keyboard page, or a key press it waits for.
#[derive(Debug, Clone)]
pub enum ShortcutsMessage {
    /// A row's keys button: wait for its new keys.
    Change(Shortcut),
    /// **Cancel** while a row waits.
    CancelCapture,
    /// A key press while a row waits (from the window listener).
    Captured {
        /// The key with the modifiers applied (iced's `modified_key`).
        key: Key,
        /// The modifiers held.
        modifiers: Modifiers,
    },
    /// **Reset** on a row: back to its default keys.
    Reset(Shortcut),
    /// **Clear** on a row: no keys at all.
    Clear(Shortcut),
    /// **Reset all**.
    ResetAll,
    /// **Swap** in the question about keys another shortcut has.
    Swap,
    /// **Cancel** in that question.
    CancelSwap,
}

/// Keys the user picked that another shortcut has: the question asks to swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict {
    /// The row being changed.
    pub shortcut: Shortcut,
    /// The keys picked for it.
    pub chord: Chord,
    /// The shortcut that has them now.
    pub other: Shortcut,
}

/// The Keyboard page's own state.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ShortcutsUi {
    /// The row waiting for its new keys.
    pub capturing: Option<Shortcut>,
    /// Why the last keys pressed were refused, under the waiting row.
    pub note: Option<&'static str>,
    /// The swap question, under its row.
    pub conflict: Option<Conflict>,
}

/// The capture message for a window event: a key press that is not a repeat.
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

/// The words for a refusal.
pub const fn refusal_note(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Reserved => RESERVED_NOTE,
        Refusal::NeedsModifier => NEEDS_MODIFIER_NOTE,
        Refusal::Unsupported => UNSUPPORTED_NOTE,
    }
}

/// The action a shortcut's row of `keys::SHORTCUTS` names.
pub fn action_of(shortcut: Shortcut) -> &'static str {
    crate::keys::SHORTCUTS
        .iter()
        .find(|row| row.bound.is_some_and(|(_, bound)| bound == shortcut))
        .map_or("", |row| row.action)
}

/// Whether a press is plain Esc: it cancels the wait.
fn is_plain_escape(key: &Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Named(Named::Escape))
        && !modifiers.control()
        && !modifiers.alt()
        && !modifiers.shift()
        && !modifiers.logo()
}

impl App {
    /// Whether the Keyboard page of Settings is on screen.
    fn keyboard_page_shown(&self) -> bool {
        self.settings_ui.open && self.settings_ui.page == SettingsPage::Keyboard
    }

    /// Stops waiting for keys and drops the page's question and note.
    pub(crate) fn stop_shortcut_capture(&mut self) {
        self.shortcuts_ui = ShortcutsUi::default();
    }

    /// Makes `keymap` the shortcuts, saves it, and drops the load notice:
    /// the user has seen and changed the list since.
    fn change_keymap(&mut self, keymap: Keymap) -> Task<Message> {
        self.keymap_dropped = 0;
        self.set_keymap(keymap)
    }

    /// Tries `chord` for `shortcut`: saved, or the swap question, or a note.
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

    /// Handles a control of the Keyboard page.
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
                // The page takes the keyboard: a ring chord's release may go
                // unseen, so its latch must not outlive the wait.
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

//! The keymap: the default shortcut chords of `keys::SHORTCUTS` plus the
//! user's own (issue #96, plan `docs/plans/rebind-shortcuts.md`, Task 1).
//!
//! Pure code: no UI and no storage. A [`Chord`] is a key with the real
//! modifiers held (Ctrl, Alt, Shift, Super/Cmd). A default row's abstract
//! "command" modifier becomes Ctrl, or Cmd on macOS, through [`Platform`].
//! A [`Keymap`] keeps only the rows the user changed, so a later change of a
//! default still reaches the rows nobody touched. Every change goes through
//! [`Keymap::set`], [`Keymap::swap`], [`Keymap::clear`] or [`Keymap::reset`],
//! and none of them ever leaves two shortcuts on one chord.
//!
//! Nothing here logs a key.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use crate::keys::{KeySpec, Platform, SHORTCUTS, Shortcut, Trigger};

/// The shortcuts a user may rebind, with the id each is saved under. Ids are
/// stable: renaming one would drop every saved binding of that row.
pub const REBINDABLE: [(Shortcut, &str); 17] = [
    (Shortcut::Settings, "settings"),
    (Shortcut::Attach, "attach"),
    (Shortcut::Switcher, "switcher"),
    (Shortcut::ToggleRoomList, "toggle_room_list"),
    (Shortcut::NextRoom, "next_room"),
    (Shortcut::PreviousRoom, "previous_room"),
    (Shortcut::NextUnread, "next_unread"),
    (Shortcut::PreviousUnread, "previous_unread"),
    (Shortcut::ToggleMute, "toggle_mute"),
    (Shortcut::ToggleDeafen, "toggle_deafen"),
    (Shortcut::ToggleCamera, "toggle_camera"),
    (Shortcut::ToggleShare, "toggle_share"),
    (Shortcut::AcceptRing, "accept_ring"),
    (Shortcut::DeclineRing, "decline_ring"),
    (Shortcut::ZoomIn, "zoom_in"),
    (Shortcut::ZoomOut, "zoom_out"),
    (Shortcut::ZoomReset, "zoom_reset"),
];

impl Shortcut {
    /// The id this shortcut is saved under, if the user may rebind it.
    pub fn id(self) -> Option<&'static str> {
        REBINDABLE
            .iter()
            .find(|(shortcut, _)| *shortcut == self)
            .map(|(_, id)| *id)
    }

    /// The rebindable shortcut saved under `id`.
    pub fn from_id(id: &str) -> Option<Self> {
        REBINDABLE
            .iter()
            .find(|(_, known)| *known == id)
            .map(|(shortcut, _)| *shortcut)
    }

    /// Whether the user may change this shortcut's keys. Tab, Shift+Tab, Esc
    /// and the switcher's arrows belong to widgets and stay fixed.
    pub fn rebindable(self) -> bool {
        self.id().is_some()
    }
}

/// The named keys a chord may use: the key, its saved name and its label.
const NAMED_KEYS: [(Named, &str, &str); 39] = [
    (Named::ArrowUp, "ArrowUp", "Up"),
    (Named::ArrowDown, "ArrowDown", "Down"),
    (Named::ArrowLeft, "ArrowLeft", "Left"),
    (Named::ArrowRight, "ArrowRight", "Right"),
    (Named::Home, "Home", "Home"),
    (Named::End, "End", "End"),
    (Named::PageUp, "PageUp", "PageUp"),
    (Named::PageDown, "PageDown", "PageDown"),
    (Named::Insert, "Insert", "Insert"),
    (Named::Delete, "Delete", "Delete"),
    (Named::Backspace, "Backspace", "Backspace"),
    (Named::Space, "Space", "Space"),
    (Named::Tab, "Tab", "Tab"),
    (Named::Enter, "Enter", "Enter"),
    (Named::Escape, "Escape", "Esc"),
    (Named::F1, "F1", "F1"),
    (Named::F2, "F2", "F2"),
    (Named::F3, "F3", "F3"),
    (Named::F4, "F4", "F4"),
    (Named::F5, "F5", "F5"),
    (Named::F6, "F6", "F6"),
    (Named::F7, "F7", "F7"),
    (Named::F8, "F8", "F8"),
    (Named::F9, "F9", "F9"),
    (Named::F10, "F10", "F10"),
    (Named::F11, "F11", "F11"),
    (Named::F12, "F12", "F12"),
    (Named::F13, "F13", "F13"),
    (Named::F14, "F14", "F14"),
    (Named::F15, "F15", "F15"),
    (Named::F16, "F16", "F16"),
    (Named::F17, "F17", "F17"),
    (Named::F18, "F18", "F18"),
    (Named::F19, "F19", "F19"),
    (Named::F20, "F20", "F20"),
    (Named::F21, "F21", "F21"),
    (Named::F22, "F22", "F22"),
    (Named::F23, "F23", "F23"),
    (Named::F24, "F24", "F24"),
];

fn named_keys() -> impl Iterator<Item = (Named, &'static str, &'static str)> {
    NAMED_KEYS.into_iter()
}

fn named_entry(named: Named) -> Option<(Named, &'static str, &'static str)> {
    named_keys().find(|(key, ..)| *key == named)
}

/// Modifier keys: pressed alone they make no chord (capture keeps waiting).
const MODIFIER_KEYS: [Named; 14] = [
    Named::Alt,
    Named::AltGraph,
    Named::CapsLock,
    Named::Control,
    Named::Fn,
    Named::FnLock,
    Named::NumLock,
    Named::ScrollLock,
    Named::Shift,
    Named::Symbol,
    Named::SymbolLock,
    Named::Meta,
    Named::Hyper,
    Named::Super,
];

fn is_function_key(named: Named) -> bool {
    named_entry(named).is_some_and(|(_, name, _)| {
        name.strip_prefix('F')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// The one lowercase character `text` stands for, if it is one character
/// that a chord can use (not whitespace, not a control character).
fn chord_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() || c.is_whitespace() || c.is_control() {
        return None;
    }
    let mut lower = c.to_lowercase();
    let low = lower.next()?;
    lower.next().is_none().then_some(low)
}

/// Why a chord cannot be used for a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A widget or the system owns these keys (Enter, Tab, Esc, the plain
    /// arrows, copy and paste, ...).
    Reserved,
    /// A chord needs Ctrl, Alt or Cmd/Super, so typing never fires it. Only
    /// the function keys may go without.
    NeedsModifier,
    /// A key a chord cannot name (a media key, an unidentified key).
    Unsupported,
}

/// A key with the modifiers held, as the user pressed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    /// The key. A character is always lowercase.
    pub key: KeySpec,
    /// Ctrl (Control on macOS).
    pub ctrl: bool,
    /// Alt (Option on macOS).
    pub alt: bool,
    /// Shift.
    pub shift: bool,
    /// Super (Windows key), Cmd on macOS.
    pub logo: bool,
}

impl Chord {
    /// The chord a default row stands for on `platform`: its "command"
    /// modifier is Ctrl, or Cmd on macOS.
    pub(crate) fn from_trigger(trigger: Trigger, platform: Platform) -> Self {
        let (ctrl, logo) = match platform {
            Platform::Mac => (false, trigger.command),
            Platform::Other => (trigger.command, false),
        };
        Self {
            key: trigger.key,
            ctrl,
            alt: trigger.alt,
            shift: trigger.shift,
            logo,
        }
    }

    /// Whether a key press is this chord. `key` is the key with the
    /// modifiers applied (iced's `modified_key`); every modifier must match.
    pub fn matches(&self, key: &Key, modifiers: Modifiers) -> bool {
        self.ctrl == modifiers.control()
            && self.alt == modifiers.alt()
            && self.shift == modifiers.shift()
            && self.logo == modifiers.logo()
            && self.is_key(key)
    }

    /// Whether `key` is this chord's key, whatever the modifiers.
    pub fn is_key(&self, key: &Key) -> bool {
        match (self.key, key.as_ref()) {
            (KeySpec::Named(want), Key::Named(got)) => want == got,
            (KeySpec::Char(want), Key::Character(got)) => {
                let mut chars = got.chars().flat_map(char::to_lowercase);
                chars.next() == Some(want) && chars.next().is_none()
            }
            _ => false,
        }
    }

    /// The chord a key press makes, for capturing a new binding. `None` for
    /// a modifier key on its own (keep waiting); `Unsupported` for a key a
    /// chord cannot name. The press is not checked against the rules: see
    /// [`Chord::refusal`].
    pub fn from_press(key: &Key, modifiers: Modifiers) -> Option<Result<Self, Refusal>> {
        let spec = match key.as_ref() {
            Key::Named(named) if MODIFIER_KEYS.contains(&named) => return None,
            Key::Named(named) => match named_entry(named) {
                Some(_) => KeySpec::Named(named),
                None => return Some(Err(Refusal::Unsupported)),
            },
            Key::Character(text) => match chord_char(text) {
                Some(c) => KeySpec::Char(c),
                None => return Some(Err(Refusal::Unsupported)),
            },
            Key::Unidentified => return Some(Err(Refusal::Unsupported)),
        };
        Some(Ok(Self {
            key: spec,
            ctrl: modifiers.control(),
            alt: modifiers.alt(),
            shift: modifiers.shift(),
            logo: modifiers.logo(),
        }))
    }

    /// Whether this is the platform's "command" chord: Ctrl (Cmd on macOS)
    /// and not the other one.
    fn is_command(&self, platform: Platform) -> bool {
        match platform {
            Platform::Mac => self.logo && !self.ctrl,
            Platform::Other => self.ctrl && !self.logo,
        }
    }

    /// Whether the composer's editor (iced 0.14 `text_editor`) gives this
    /// chord an editing meaning of its own on `platform`. The composer
    /// matches shortcuts before the editor's keys, so such a chord as a
    /// shortcut would take the edit away while the composer has focus.
    ///
    /// - Backspace and Delete delete whatever the modifiers.
    /// - Left, Right, Home and End jump a word or to the end of the message
    ///   with the "jump" modifier (Ctrl, Alt on macOS), with or without
    ///   Shift to select.
    /// - On macOS, Cmd+Left/Right go to the start or end of the line, and
    ///   Ctrl+A/E/B/F/H/D are the line-editing keys the editor maps.
    ///
    /// Up and Down with Ctrl or Alt move as the plain arrows do, so they
    /// stay free (the default room keys use them).
    fn is_editor_key(&self, platform: Platform) -> bool {
        match self.key {
            KeySpec::Named(Named::Backspace | Named::Delete) => true,
            KeySpec::Named(
                named @ (Named::ArrowLeft | Named::ArrowRight | Named::Home | Named::End),
            ) => match platform {
                Platform::Other => self.ctrl,
                Platform::Mac => {
                    self.alt || (self.logo && matches!(named, Named::ArrowLeft | Named::ArrowRight))
                }
            },
            KeySpec::Char(c) => {
                platform == Platform::Mac
                    && self.ctrl
                    && !self.alt
                    && !self.shift
                    && !self.logo
                    && matches!(c, 'a' | 'e' | 'b' | 'f' | 'h' | 'd')
            }
            KeySpec::Named(_) => false,
        }
    }

    /// Why this chord cannot be a custom shortcut on `platform`, if it
    /// cannot.
    pub fn refusal(&self, platform: Platform) -> Option<Refusal> {
        let any_modifier = self.ctrl || self.alt || self.logo;
        if let KeySpec::Char(c) = self.key
            && chord_char(&c.to_string()) != Some(c)
        {
            return Some(Refusal::Unsupported);
        }
        if self.is_editor_key(platform) {
            return Some(Refusal::Reserved);
        }
        match self.key {
            KeySpec::Named(Named::Enter | Named::Tab | Named::Escape) => {
                return Some(Refusal::Reserved);
            }
            // The composer's and the switcher's arrows; Shift+arrow selects.
            KeySpec::Named(Named::ArrowUp | Named::ArrowDown) if !any_modifier => {
                return Some(Refusal::Reserved);
            }
            KeySpec::Named(named) if named_entry(named).is_none() => {
                return Some(Refusal::Unsupported);
            }
            KeySpec::Char(c) if self.is_command(platform) && !self.alt => {
                // Copy, paste, cut, select all, undo, redo.
                let edit = if self.shift {
                    c == 'z'
                } else {
                    matches!(c, 'c' | 'v' | 'x' | 'a' | 'z' | 'y')
                };
                if edit {
                    return Some(Refusal::Reserved);
                }
            }
            _ => {}
        }
        let function = matches!(self.key, KeySpec::Named(named) if is_function_key(named));
        (!any_modifier && !function).then_some(Refusal::NeedsModifier)
    }

    /// How Settings shows the chord: "Ctrl+Shift+M", "Alt+Down", "Cmd+K" on
    /// macOS, "Super+K" elsewhere.
    pub fn label(&self, platform: Platform) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (
                self.logo,
                match platform {
                    Platform::Mac => "Cmd",
                    Platform::Other => "Super",
                },
            ),
        ] {
            if on {
                out.push_str(name);
                out.push('+');
            }
        }
        match self.key {
            KeySpec::Char(c) => {
                let mut upper = c.to_uppercase();
                match (upper.next(), upper.next()) {
                    (Some(u), None) => out.push(u),
                    _ => out.push(c),
                }
            }
            KeySpec::Named(named) => match named_entry(named) {
                Some((_, _, label)) => out.push_str(label),
                None => out.push('?'),
            },
        }
        out
    }
}

/// Saved as "Ctrl+Alt+Shift+Super+key", modifiers in that order, a
/// character key lowercase ("Ctrl+Shift+m", "Alt+ArrowDown", "Ctrl++").
impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
            (self.logo, "Super+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        match self.key {
            KeySpec::Char(c) => write!(f, "{c}"),
            KeySpec::Named(named) => match named_entry(named) {
                Some((_, name, _)) => f.write_str(name),
                None => f.write_str("?"),
            },
        }
    }
}

/// A saved chord that cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseChordError;

impl fmt::Display for ParseChordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a key chord")
    }
}

impl std::error::Error for ParseChordError {}

impl FromStr for Chord {
    type Err = ParseChordError;

    /// Reads the saved form. Modifiers may come in any order but only once;
    /// a key part of "+" is the plus key.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut chord = Self {
            key: KeySpec::Char(' '),
            ctrl: false,
            alt: false,
            shift: false,
            logo: false,
        };
        let mut rest = text;
        'strip: loop {
            for prefix in ["Ctrl+", "Alt+", "Shift+", "Super+"] {
                let Some(after) = rest.strip_prefix(prefix) else {
                    continue;
                };
                if after.is_empty() {
                    break 'strip;
                }
                let flag = match prefix {
                    "Ctrl+" => &mut chord.ctrl,
                    "Alt+" => &mut chord.alt,
                    "Shift+" => &mut chord.shift,
                    _ => &mut chord.logo,
                };
                if std::mem::replace(flag, true) {
                    return Err(ParseChordError);
                }
                rest = after;
                continue 'strip;
            }
            break;
        }
        chord.key = if let Some((named, ..)) = named_keys().find(|(_, name, _)| *name == rest) {
            KeySpec::Named(named)
        } else {
            KeySpec::Char(chord_char(rest).ok_or(ParseChordError)?)
        };
        Ok(chord)
    }
}

/// What an on-screen hint says in place of the keys of a cleared shortcut.
pub const NO_KEY: &str = "no key";

/// Why [`Keymap::set`] (or a sibling) changed nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetError {
    /// The shortcut's keys are fixed.
    NotRebindable,
    /// The chord cannot be used.
    Refused(Refusal),
    /// Another shortcut has the chord: the caller may offer [`Keymap::swap`].
    Taken(Shortcut),
}

/// The bound shortcuts of `SHORTCUTS`, in table order.
fn bound_rows() -> impl Iterator<Item = (Trigger, Shortcut)> {
    SHORTCUTS.iter().filter_map(|row| row.bound)
}

/// The defaults plus the user's changes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Keymap {
    platform: Platform,
    /// Only the changed rows; `None` is a row the user cleared.
    overrides: BTreeMap<Shortcut, Option<Chord>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::new(Platform::current())
    }
}

impl Keymap {
    /// The defaults of `platform`, with nothing changed.
    pub fn new(platform: Platform) -> Self {
        Self {
            platform,
            overrides: BTreeMap::new(),
        }
    }

    /// The platform the chords are for.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// The table's chord for `shortcut` on this platform.
    pub fn default_chord(&self, shortcut: Shortcut) -> Option<Chord> {
        bound_rows()
            .find(|(_, bound)| *bound == shortcut)
            .map(|(trigger, _)| Chord::from_trigger(trigger, self.platform))
    }

    /// The chord that fires `shortcut` now: the user's, else the default.
    /// `None` when the user cleared it.
    pub fn effective(&self, shortcut: Shortcut) -> Option<Chord> {
        match self.overrides.get(&shortcut) {
            Some(custom) => *custom,
            None => self.default_chord(shortcut),
        }
    }

    /// The keys that fire `shortcut` now, as the user reads them
    /// ("Ctrl+Shift+A", "Cmd+K" on macOS). `None` when the user cleared it.
    pub fn label(&self, shortcut: Shortcut) -> Option<String> {
        self.effective(shortcut)
            .map(|chord| chord.label(self.platform))
    }

    /// `words` with the keys of `shortcut` in brackets, for a button or a
    /// tooltip: "Search rooms (Ctrl+K)", or just "Search rooms" when the
    /// shortcut has no keys.
    pub fn with_keys(&self, words: &str, shortcut: Shortcut) -> String {
        match self.label(shortcut) {
            Some(keys) => format!("{words} ({keys})"),
            None => words.to_owned(),
        }
    }

    /// The incoming-call card's line about the keys that answer it.
    pub fn ring_keys_line(&self) -> String {
        match (
            self.label(Shortcut::AcceptRing),
            self.label(Shortcut::DeclineRing),
        ) {
            (None, None) => "No keys accept or decline a call.".to_owned(),
            (accept, decline) => format!(
                "Keys: {} accepts, {} declines.",
                accept.as_deref().unwrap_or(NO_KEY),
                decline.as_deref().unwrap_or(NO_KEY),
            ),
        }
    }

    /// The Appearance page's note about the text-size keys, or `None` when
    /// all three are cleared.
    pub fn zoom_note(&self) -> Option<String> {
        let larger = self.label(Shortcut::ZoomIn);
        let smaller = self.label(Shortcut::ZoomOut);
        let reset = self.label(Shortcut::ZoomReset);
        let mut clauses = Vec::new();
        match (larger, smaller) {
            (Some(larger), Some(smaller)) => {
                clauses.push(format!("{larger} and {smaller} change the text size"));
            }
            (Some(larger), None) => clauses.push(format!("{larger} makes the text larger")),
            (None, Some(smaller)) => clauses.push(format!("{smaller} makes the text smaller")),
            (None, None) => {}
        }
        if let Some(reset) = reset {
            clauses.push(if clauses.is_empty() {
                format!("{reset} resets the text size")
            } else {
                format!("{reset} resets it")
            });
        }
        (!clauses.is_empty()).then(|| format!("{}.", clauses.join(", ")))
    }

    /// Whether the user changed (or cleared) `shortcut`.
    pub fn is_custom(&self, shortcut: Shortcut) -> bool {
        self.overrides.contains_key(&shortcut)
    }

    /// Whether nothing is changed.
    pub fn is_default(&self) -> bool {
        self.overrides.is_empty()
    }

    /// The shortcut a key press stands for, if any. `key` is the key with
    /// the modifiers applied (iced's `modified_key`).
    pub fn shortcut_for(&self, key: &Key, modifiers: Modifiers) -> Option<Shortcut> {
        bound_rows().map(|(_, shortcut)| shortcut).find(|shortcut| {
            self.effective(*shortcut)
                .is_some_and(|chord| chord.matches(key, modifiers))
        })
    }

    /// The shortcut that has `chord` now, if any.
    pub fn owner(&self, chord: Chord) -> Option<Shortcut> {
        bound_rows()
            .map(|(_, shortcut)| shortcut)
            .find(|shortcut| self.effective(*shortcut) == Some(chord))
    }

    /// Stores `chord` for `shortcut`, dropping the override when it is the
    /// default. No checks.
    fn put(&mut self, shortcut: Shortcut, chord: Option<Chord>) {
        if chord == self.default_chord(shortcut) {
            self.overrides.remove(&shortcut);
        } else {
            self.overrides.insert(shortcut, chord);
        }
    }

    fn check(&self, shortcut: Shortcut, chord: Chord) -> Result<(), SetError> {
        if !shortcut.rebindable() {
            return Err(SetError::NotRebindable);
        }
        if let Some(refusal) = chord.refusal(self.platform) {
            return Err(SetError::Refused(refusal));
        }
        Ok(())
    }

    /// Gives `shortcut` the keys `chord`, unless another shortcut has them
    /// ([`SetError::Taken`]).
    pub fn set(&mut self, shortcut: Shortcut, chord: Chord) -> Result<(), SetError> {
        self.check(shortcut, chord)?;
        match self.owner(chord) {
            Some(other) if other != shortcut => Err(SetError::Taken(other)),
            _ => {
                self.put(shortcut, Some(chord));
                Ok(())
            }
        }
    }

    /// Gives `shortcut` the keys `chord`; the shortcut that had them takes
    /// `shortcut`'s old keys (none, if it was cleared).
    pub fn swap(&mut self, shortcut: Shortcut, chord: Chord) -> Result<(), SetError> {
        self.check(shortcut, chord)?;
        match self.owner(chord) {
            Some(other) if other != shortcut => {
                if !other.rebindable() {
                    return Err(SetError::Taken(other));
                }
                let old = self.effective(shortcut);
                self.put(other, old);
                self.put(shortcut, Some(chord));
                Ok(())
            }
            _ => {
                self.put(shortcut, Some(chord));
                Ok(())
            }
        }
    }

    /// Unbinds `shortcut`: no keys fire it.
    pub fn clear(&mut self, shortcut: Shortcut) -> Result<(), SetError> {
        if !shortcut.rebindable() {
            return Err(SetError::NotRebindable);
        }
        self.put(shortcut, None);
        Ok(())
    }

    /// Back to the default keys, unless another shortcut has them now
    /// ([`SetError::Taken`]: the caller may offer [`Keymap::swap`] with
    /// [`Keymap::default_chord`]).
    pub fn reset(&mut self, shortcut: Shortcut) -> Result<(), SetError> {
        let Some(chord) = self.default_chord(shortcut) else {
            return Err(SetError::NotRebindable);
        };
        self.set(shortcut, chord)
    }

    /// Every shortcut back to its default.
    pub fn reset_all(&mut self) {
        self.overrides.clear();
    }

    /// The changed rows as (id, saved chord), in table order; a cleared row
    /// is saved as an empty chord.
    pub fn saved(&self) -> Vec<(String, String)> {
        bound_rows()
            .filter_map(|(_, shortcut)| {
                let chord = self.overrides.get(&shortcut)?;
                let id = shortcut.id()?;
                Some((
                    id.to_owned(),
                    chord.map(|chord| chord.to_string()).unwrap_or_default(),
                ))
            })
            .collect()
    }

    /// The keymap saved as `pairs` (see [`Keymap::saved`]), and how many
    /// pairs could not be used: an unknown, fixed or repeated id, a chord
    /// that cannot be read or used, or one that collides with another row.
    /// Such a row keeps its default.
    pub fn from_saved<I, K, V>(pairs: I, platform: Platform) -> (Self, usize)
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        let mut map = Self::new(platform);
        let mut seen = Vec::new();
        let mut dropped = 0;
        for (id, chord) in pairs {
            let Some(shortcut) = Shortcut::from_id(id.as_ref()) else {
                dropped += 1;
                continue;
            };
            if seen.contains(&shortcut) {
                dropped += 1;
                continue;
            }
            seen.push(shortcut);
            let chord = chord.as_ref();
            let chord = if chord.is_empty() {
                None
            } else {
                match chord.parse::<Chord>() {
                    Ok(chord) if chord.refusal(platform).is_none() => Some(chord),
                    _ => {
                        dropped += 1;
                        continue;
                    }
                }
            };
            map.put(shortcut, chord);
        }
        dropped += map.drop_collisions();
        (map, dropped)
    }

    /// While two rows share a chord, drops the override of the last changed
    /// row (in table order) among them. The defaults never collide, so this
    /// ends. Returns how many overrides were dropped.
    fn drop_collisions(&mut self) -> usize {
        let mut dropped = 0;
        while let Some(chord) = self.shared_chord() {
            let last = bound_rows()
                .map(|(_, shortcut)| shortcut)
                .filter(|shortcut| {
                    self.effective(*shortcut) == Some(chord) && self.is_custom(*shortcut)
                })
                .last();
            let Some(last) = last else {
                break;
            };
            self.overrides.remove(&last);
            dropped += 1;
        }
        dropped
    }

    /// A chord that two or more rows have now.
    fn shared_chord(&self) -> Option<Chord> {
        let chords: Vec<Chord> = bound_rows()
            .filter_map(|(_, shortcut)| self.effective(shortcut))
            .collect();
        chords
            .iter()
            .enumerate()
            .find(|(i, chord)| chords[i + 1..].contains(chord))
            .map(|(_, chord)| *chord)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::composer_takes;

    const OTHER: Platform = Platform::Other;
    const MAC: Platform = Platform::Mac;

    fn chord(text: &str) -> Chord {
        text.parse().unwrap_or_else(|_| panic!("{text} parses"))
    }

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn all_bound() -> Vec<Shortcut> {
        bound_rows().map(|(_, shortcut)| shortcut).collect()
    }

    #[test]
    fn the_rebindable_rows_are_the_composer_chords() {
        for shortcut in all_bound() {
            assert_eq!(
                shortcut.rebindable(),
                composer_takes(shortcut),
                "{shortcut:?}"
            );
        }
        assert_eq!(
            all_bound().iter().filter(|s| s.rebindable()).count(),
            REBINDABLE.len()
        );
    }

    #[test]
    fn saved_ids_never_change() {
        let ids: Vec<&str> = REBINDABLE.iter().map(|(_, id)| *id).collect();
        assert_eq!(
            ids,
            [
                "settings",
                "attach",
                "switcher",
                "toggle_room_list",
                "next_room",
                "previous_room",
                "next_unread",
                "previous_unread",
                "toggle_mute",
                "toggle_deafen",
                "toggle_camera",
                "toggle_share",
                "accept_ring",
                "decline_ring",
                "zoom_in",
                "zoom_out",
                "zoom_reset",
            ]
        );
        for (shortcut, id) in REBINDABLE {
            assert_eq!(Shortcut::from_id(id), Some(shortcut));
            assert_eq!(shortcut.id(), Some(id));
        }
        assert_eq!(Shortcut::from_id("escape"), None);
        assert_eq!(Shortcut::Escape.id(), None);
    }

    #[test]
    fn every_default_label_is_the_tables_text() {
        let map = Keymap::new(OTHER);
        for row in SHORTCUTS {
            let Some((_, shortcut)) = row.bound else {
                continue;
            };
            let label = map.default_chord(shortcut).expect("bound").label(OTHER);
            assert_eq!(label, row.keys, "{shortcut:?}");
        }
    }

    #[test]
    fn defaults_are_ctrl_elsewhere_and_cmd_on_macos() {
        let other = Keymap::new(OTHER).effective(Shortcut::Switcher).expect("k");
        let mac = Keymap::new(MAC).effective(Shortcut::Switcher).expect("k");
        assert!(other.ctrl && !other.logo);
        assert!(mac.logo && !mac.ctrl);
        assert_eq!(other.label(OTHER), "Ctrl+K");
        assert_eq!(mac.label(MAC), "Cmd+K");
        assert_eq!(
            Keymap::new(MAC).shortcut_for(&ch("k"), Modifiers::LOGO),
            Some(Shortcut::Switcher)
        );
        assert_eq!(
            Keymap::new(MAC).shortcut_for(&ch("k"), Modifiers::CTRL),
            None
        );
        // Alt+Down has no command modifier: the same on both.
        assert_eq!(
            Keymap::new(MAC).effective(Shortcut::NextRoom),
            Keymap::new(OTHER).effective(Shortcut::NextRoom)
        );
    }

    #[test]
    fn every_rebindable_default_passes_the_rules() {
        for platform in [OTHER, MAC] {
            let map = Keymap::new(platform);
            for (shortcut, _) in REBINDABLE {
                let chord = map.default_chord(shortcut).expect("bound");
                assert_eq!(chord.refusal(platform), None, "{shortcut:?} {platform:?}");
            }
        }
    }

    #[test]
    fn saved_text_round_trips() {
        for text in [
            "Ctrl+k",
            "Ctrl+Shift+m",
            "Alt+ArrowDown",
            "Ctrl+Alt+Shift+Super+F5",
            "Super+k",
            "Ctrl++",
            "Ctrl+Shift++",
            "Alt+,",
            "F1",
            "Ctrl+Escape",
            "Ctrl+é",
        ] {
            let parsed = chord(text);
            assert_eq!(parsed.to_string(), text);
            assert_eq!(chord(&parsed.to_string()), parsed);
        }
        // Any order reads; the saved form has one order.
        assert_eq!(chord("Shift+Ctrl+m").to_string(), "Ctrl+Shift+m");
        assert_eq!(chord("Ctrl+M"), chord("Ctrl+m"));
        assert_eq!(chord("Ctrl++").key, KeySpec::Char('+'));
        // Every named key reads back.
        for (named, name, _) in named_keys() {
            assert_eq!(chord(&format!("Ctrl+{name}")).key, KeySpec::Named(named));
        }
    }

    #[test]
    fn bad_saved_text_is_refused() {
        for text in [
            "",
            "Ctrl+",
            "Ctrl",
            "Ctrl+Ctrl+k",
            "Ctrl+Shift+Shift+k",
            "Ctrl+kk",
            "Ctrl+Hyper",
            "Ctrl+MediaPlay",
            "Ctrl+ ",
            "Ctrl+\n",
            "ctrl+k",
            "Ctrl+F25",
        ] {
            assert!(text.parse::<Chord>().is_err(), "{text:?}");
        }
    }

    #[test]
    fn labels_name_the_platforms_keys() {
        assert_eq!(chord("Ctrl+Shift+m").label(OTHER), "Ctrl+Shift+M");
        assert_eq!(chord("Super+k").label(OTHER), "Super+K");
        assert_eq!(chord("Super+k").label(MAC), "Cmd+K");
        assert_eq!(chord("Ctrl+Super+k").label(MAC), "Ctrl+Cmd+K");
        assert_eq!(chord("Alt+ArrowLeft").label(OTHER), "Alt+Left");
        assert_eq!(chord("Ctrl+Escape").label(OTHER), "Ctrl+Esc");
        assert_eq!(chord("Ctrl+ß").label(OTHER), "Ctrl+ß");
    }

    #[test]
    fn reserved_keys_are_refused() {
        for text in [
            "Enter",
            "Shift+Enter",
            "Ctrl+Enter",
            "Tab",
            "Shift+Tab",
            "Ctrl+Tab",
            "Escape",
            "Ctrl+Escape",
            "ArrowUp",
            "ArrowDown",
            "Shift+ArrowUp",
            "Shift+ArrowDown",
            "Ctrl+c",
            "Ctrl+v",
            "Ctrl+x",
            "Ctrl+a",
            "Ctrl+z",
            "Ctrl+y",
            "Ctrl+Shift+z",
        ] {
            assert_eq!(
                chord(text).refusal(OTHER),
                Some(Refusal::Reserved),
                "{text}"
            );
        }
        // On macOS the editing keys are on Cmd, and Ctrl+C is free.
        assert_eq!(chord("Super+c").refusal(MAC), Some(Refusal::Reserved));
        assert_eq!(chord("Ctrl+c").refusal(MAC), None);
        assert_eq!(chord("Super+c").refusal(OTHER), None);
        // With Alt or Shift they are not the editing keys.
        assert_eq!(chord("Ctrl+Alt+c").refusal(OTHER), None);
        assert_eq!(chord("Ctrl+Shift+c").refusal(OTHER), None);
        // Arrows with a modifier are fine.
        assert_eq!(chord("Alt+ArrowUp").refusal(OTHER), None);
        assert_eq!(chord("Ctrl+ArrowDown").refusal(OTHER), None);
    }

    #[test]
    fn the_composers_editing_keys_are_refused() {
        // iced 0.14's text_editor: deleting, word and document jumps, and
        // selecting by them (`Binding::from_key_press`, `Motion::widen`).
        for text in [
            "Backspace",
            "Delete",
            "Ctrl+Backspace",
            "Ctrl+Delete",
            "Alt+Backspace",
            "Shift+Delete",
            "Super+Backspace",
            "Ctrl+ArrowLeft",
            "Ctrl+ArrowRight",
            "Ctrl+Shift+ArrowLeft",
            "Ctrl+Shift+ArrowRight",
            "Ctrl+Home",
            "Ctrl+End",
            "Ctrl+Shift+Home",
            "Ctrl+Shift+End",
            "Ctrl+Alt+ArrowLeft",
        ] {
            assert_eq!(
                chord(text).refusal(OTHER),
                Some(Refusal::Reserved),
                "{text}"
            );
        }
        for text in [
            "Backspace",
            "Super+Backspace",
            "Alt+Delete",
            "Alt+ArrowLeft",
            "Alt+ArrowRight",
            "Alt+Shift+ArrowLeft",
            "Alt+Home",
            "Alt+Shift+End",
            "Super+ArrowLeft",
            "Super+ArrowRight",
            "Super+Shift+ArrowRight",
            "Ctrl+Alt+ArrowLeft",
            "Ctrl+a",
            "Ctrl+e",
            "Ctrl+b",
            "Ctrl+f",
            "Ctrl+h",
            "Ctrl+d",
        ] {
            assert_eq!(
                chord(text).refusal(MAC),
                Some(Refusal::Reserved),
                "{text} on macOS"
            );
        }
        // Only the jump modifier jumps: Alt+Left elsewhere, Ctrl+Left on
        // macOS and Cmd+Home move as the plain keys do, and Ctrl with
        // another modifier is not a macOS line-editing key.
        for text in ["Alt+ArrowLeft", "Alt+Home", "Super+ArrowLeft", "Ctrl+e"] {
            assert_eq!(chord(text).refusal(OTHER), None, "{text}");
        }
        for text in [
            "Ctrl+ArrowLeft",
            "Super+Home",
            "Ctrl+Shift+e",
            "Ctrl+Alt+d",
            "Ctrl+k",
        ] {
            assert_eq!(chord(text).refusal(MAC), None, "{text} on macOS");
        }
        // Up and Down with a modifier move as the plain arrows do: the
        // default room keys live there.
        for text in ["Ctrl+ArrowUp", "Ctrl+Shift+ArrowDown", "Alt+ArrowDown"] {
            assert_eq!(chord(text).refusal(OTHER), None, "{text}");
            assert_eq!(chord(text).refusal(MAC), None, "{text} on macOS");
        }
    }

    #[test]
    fn hints_name_the_keys_in_use() {
        let mut map = Keymap::new(OTHER);
        assert_eq!(map.label(Shortcut::Switcher).as_deref(), Some("Ctrl+K"));
        assert_eq!(
            map.with_keys("Search rooms", Shortcut::Switcher),
            "Search rooms (Ctrl+K)"
        );
        assert_eq!(
            map.ring_keys_line(),
            "Keys: Ctrl+Shift+A accepts, Ctrl+Shift+X declines."
        );
        assert_eq!(
            map.zoom_note().as_deref(),
            Some("Ctrl+= and Ctrl+- change the text size, Ctrl+0 resets it.")
        );
        assert_eq!(
            Keymap::new(MAC).ring_keys_line(),
            "Keys: Shift+Cmd+A accepts, Shift+Cmd+X declines."
        );

        // A rebound row shows its new keys; a cleared one shows none.
        map.set(Shortcut::AcceptRing, chord("Alt+j")).expect("free");
        map.clear(Shortcut::Switcher).expect("clear");
        map.set(Shortcut::ZoomIn, chord("Ctrl+Alt+="))
            .expect("free");
        assert_eq!(map.label(Shortcut::Switcher), None);
        assert_eq!(
            map.with_keys("Search rooms", Shortcut::Switcher),
            "Search rooms"
        );
        assert_eq!(
            map.ring_keys_line(),
            "Keys: Alt+J accepts, Ctrl+Shift+X declines."
        );
        assert_eq!(
            map.zoom_note().as_deref(),
            Some("Ctrl+Alt+= and Ctrl+- change the text size, Ctrl+0 resets it.")
        );

        map.clear(Shortcut::DeclineRing).expect("clear");
        assert_eq!(
            map.ring_keys_line(),
            "Keys: Alt+J accepts, no key declines."
        );
        map.clear(Shortcut::AcceptRing).expect("clear");
        assert_eq!(map.ring_keys_line(), "No keys accept or decline a call.");

        map.clear(Shortcut::ZoomOut).expect("clear");
        assert_eq!(
            map.zoom_note().as_deref(),
            Some("Ctrl+Alt+= makes the text larger, Ctrl+0 resets it.")
        );
        map.clear(Shortcut::ZoomIn).expect("clear");
        assert_eq!(
            map.zoom_note().as_deref(),
            Some("Ctrl+0 resets the text size.")
        );
        map.reset(Shortcut::ZoomOut).expect("default is free");
        assert_eq!(
            map.zoom_note().as_deref(),
            Some("Ctrl+- makes the text smaller, Ctrl+0 resets it.")
        );
        map.clear(Shortcut::ZoomOut).expect("clear");
        map.clear(Shortcut::ZoomReset).expect("clear");
        assert_eq!(map.zoom_note(), None);
    }

    #[test]
    fn a_chord_needs_a_modifier_unless_it_is_a_function_key() {
        for text in [
            "k",
            "Shift+k",
            "ArrowLeft",
            "Shift+ArrowLeft",
            "Space",
            "Home",
        ] {
            assert_eq!(
                chord(text).refusal(OTHER),
                Some(Refusal::NeedsModifier),
                "{text}"
            );
        }
        for text in ["F1", "Shift+F12", "F24", "Alt+k", "Super+k", "Ctrl+Space"] {
            assert_eq!(chord(text).refusal(OTHER), None, "{text}");
        }
    }

    #[test]
    fn a_press_becomes_a_chord_and_a_modifier_alone_waits() {
        use iced::keyboard::key::Named as N;
        assert_eq!(
            Chord::from_press(&ch("K"), Modifiers::CTRL | Modifiers::SHIFT),
            Some(Ok(chord("Ctrl+Shift+k")))
        );
        assert_eq!(
            Chord::from_press(&Key::Named(N::ArrowDown), Modifiers::ALT),
            Some(Ok(chord("Alt+ArrowDown")))
        );
        for named in MODIFIER_KEYS {
            assert_eq!(Chord::from_press(&Key::Named(named), Modifiers::CTRL), None);
        }
        assert_eq!(
            Chord::from_press(&Key::Named(N::MediaPlayPause), Modifiers::CTRL),
            Some(Err(Refusal::Unsupported))
        );
        assert_eq!(
            Chord::from_press(&Key::Unidentified, Modifiers::CTRL),
            Some(Err(Refusal::Unsupported))
        );
        assert_eq!(
            Chord::from_press(&ch("ab"), Modifiers::CTRL),
            Some(Err(Refusal::Unsupported))
        );
        // A captured chord fires on the same press.
        let captured = chord("Ctrl+Shift+k");
        assert!(captured.matches(&ch("K"), Modifiers::CTRL | Modifiers::SHIFT));
        assert!(!captured.matches(&ch("K"), Modifiers::CTRL));
        assert!(!captured.matches(
            &ch("K"),
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT
        ));
    }

    #[test]
    fn set_moves_a_shortcut_and_frees_its_old_keys() {
        let mut map = Keymap::new(OTHER);
        map.set(Shortcut::Switcher, chord("Ctrl+j")).expect("free");
        assert_eq!(
            map.shortcut_for(&ch("j"), Modifiers::CTRL),
            Some(Shortcut::Switcher)
        );
        assert_eq!(map.shortcut_for(&ch("k"), Modifiers::CTRL), None);
        assert!(map.is_custom(Shortcut::Switcher));
        // Setting the default again stores nothing.
        map.set(Shortcut::Switcher, chord("Ctrl+k"))
            .expect("default");
        assert!(map.is_default());
    }

    #[test]
    fn set_refuses_taken_reserved_and_fixed() {
        let mut map = Keymap::new(OTHER);
        assert_eq!(
            map.set(Shortcut::Switcher, chord("Ctrl+u")),
            Err(SetError::Taken(Shortcut::Attach))
        );
        assert_eq!(
            map.set(Shortcut::Switcher, chord("Ctrl+c")),
            Err(SetError::Refused(Refusal::Reserved))
        );
        assert_eq!(
            map.set(Shortcut::Switcher, chord("j")),
            Err(SetError::Refused(Refusal::NeedsModifier))
        );
        assert_eq!(
            map.set(Shortcut::Escape, chord("Ctrl+j")),
            Err(SetError::NotRebindable)
        );
        assert_eq!(map.clear(Shortcut::FocusNext), Err(SetError::NotRebindable));
        assert!(map.is_default());
    }

    #[test]
    fn swap_trades_keys_both_ways() {
        let mut map = Keymap::new(OTHER);
        map.swap(Shortcut::Switcher, chord("Ctrl+u")).expect("swap");
        assert_eq!(map.effective(Shortcut::Switcher), Some(chord("Ctrl+u")));
        assert_eq!(map.effective(Shortcut::Attach), Some(chord("Ctrl+k")));
        // And back: both rows are defaults again.
        map.swap(Shortcut::Switcher, chord("Ctrl+k")).expect("swap");
        assert!(map.is_default());
        // A swap onto free keys is a set.
        map.swap(Shortcut::Attach, chord("Ctrl+j")).expect("free");
        assert_eq!(map.effective(Shortcut::Attach), Some(chord("Ctrl+j")));
    }

    #[test]
    fn swapping_with_a_cleared_row_clears_the_other() {
        let mut map = Keymap::new(OTHER);
        map.clear(Shortcut::Switcher).expect("clear");
        map.swap(Shortcut::Switcher, chord("Ctrl+u")).expect("swap");
        assert_eq!(map.effective(Shortcut::Switcher), Some(chord("Ctrl+u")));
        assert_eq!(map.effective(Shortcut::Attach), None);
        assert_eq!(
            map.shortcut_for(&ch("u"), Modifiers::CTRL),
            Some(Shortcut::Switcher)
        );
    }

    #[test]
    fn a_cleared_shortcut_fires_on_nothing() {
        let mut map = Keymap::new(OTHER);
        map.clear(Shortcut::Switcher).expect("clear");
        assert_eq!(map.effective(Shortcut::Switcher), None);
        assert_eq!(map.shortcut_for(&ch("k"), Modifiers::CTRL), None);
        assert!(map.is_custom(Shortcut::Switcher));
        // Its old keys are free for another row.
        map.set(Shortcut::Attach, chord("Ctrl+k")).expect("free");
        assert_eq!(
            map.shortcut_for(&ch("k"), Modifiers::CTRL),
            Some(Shortcut::Attach)
        );
    }

    #[test]
    fn resetting_onto_held_defaults_asks_for_a_swap() {
        let mut map = Keymap::new(OTHER);
        map.set(Shortcut::Switcher, chord("Ctrl+j")).expect("free");
        map.set(Shortcut::Attach, chord("Ctrl+k"))
            .expect("now free");
        assert_eq!(
            map.reset(Shortcut::Switcher),
            Err(SetError::Taken(Shortcut::Attach))
        );
        let default = map.default_chord(Shortcut::Switcher).expect("bound");
        map.swap(Shortcut::Switcher, default).expect("swap");
        assert!(!map.is_custom(Shortcut::Switcher));
        assert_eq!(map.effective(Shortcut::Attach), Some(chord("Ctrl+j")));
        map.reset(Shortcut::Attach).expect("default is free");
        assert!(map.is_default());
        assert_eq!(map.reset(Shortcut::Escape), Err(SetError::NotRebindable));
    }

    #[test]
    fn reset_all_restores_every_default() {
        let mut map = Keymap::new(OTHER);
        map.swap(Shortcut::Switcher, chord("Ctrl+u")).expect("swap");
        map.clear(Shortcut::ZoomIn).expect("clear");
        map.reset_all();
        assert_eq!(map, Keymap::new(OTHER));
    }

    #[test]
    fn saved_rows_load_back() {
        let mut map = Keymap::new(OTHER);
        map.set(Shortcut::ToggleMute, chord("Ctrl+Alt+m"))
            .expect("free");
        map.swap(Shortcut::Switcher, chord("Ctrl+u")).expect("swap");
        map.clear(Shortcut::ZoomReset).expect("clear");
        let saved = map.saved();
        assert_eq!(
            saved,
            [
                ("switcher".to_owned(), "Ctrl+u".to_owned()),
                ("attach".to_owned(), "Ctrl+k".to_owned()),
                ("toggle_mute".to_owned(), "Ctrl+Alt+m".to_owned()),
                ("zoom_reset".to_owned(), String::new()),
            ]
        );
        assert_eq!(Keymap::from_saved(saved, OTHER), (map, 0));
        assert!(Keymap::new(OTHER).saved().is_empty());
    }

    #[test]
    fn unusable_saved_rows_fall_back_to_their_default() {
        let (map, dropped) = Keymap::from_saved(
            [
                ("switcher", "Ctrl+j"),
                ("no_such_row", "Ctrl+q"),
                ("escape", "Ctrl+q"),
                ("switcher", "Ctrl+l"),
                ("attach", "Ctrl+Ctrl+u"),
                ("settings", "Ctrl+c"),
                ("zoom_in", "q"),
                ("zoom_out", "Ctrl+-"),
            ],
            OTHER,
        );
        assert_eq!(dropped, 6);
        assert_eq!(map.effective(Shortcut::Switcher), Some(chord("Ctrl+j")));
        for shortcut in [
            Shortcut::Attach,
            Shortcut::Settings,
            Shortcut::ZoomIn,
            Shortcut::ZoomOut,
        ] {
            assert!(!map.is_custom(shortcut), "{shortcut:?}");
        }
    }

    #[test]
    fn colliding_saved_rows_drop_the_later_ones() {
        // Two rows on one chord: the later one in the table loses.
        let (map, dropped) =
            Keymap::from_saved([("attach", "Ctrl+j"), ("switcher", "Ctrl+j")], OTHER);
        assert_eq!(dropped, 1);
        assert_eq!(map.effective(Shortcut::Switcher), Some(chord("Ctrl+j")));
        assert!(!map.is_custom(Shortcut::Attach));
        // A row on another row's default: the changed row loses.
        let (map, dropped) = Keymap::from_saved([("attach", "Ctrl+k")], OTHER);
        assert_eq!(dropped, 1);
        assert!(map.is_default());
        // A swap saved on both rows is fine.
        let (map, dropped) =
            Keymap::from_saved([("attach", "Ctrl+k"), ("switcher", "Ctrl+u")], OTHER);
        assert_eq!(dropped, 0);
        assert_eq!(map.effective(Shortcut::Attach), Some(chord("Ctrl+k")));
        // Dropping one override can uncover another collision: a chain.
        let (map, dropped) = Keymap::from_saved(
            [
                ("switcher", "Ctrl+u"),
                ("attach", "Ctrl+j"),
                ("settings", "Ctrl+j"),
            ],
            OTHER,
        );
        // settings loses Ctrl+j; attach keeps it; switcher on Ctrl+u is free.
        assert_eq!(dropped, 1);
        assert_eq!(map.shared_chord(), None);
        let (map, dropped) = Keymap::from_saved(
            [
                ("toggle_room_list", "Ctrl+u"),
                ("attach", "Ctrl+b"),
                ("switcher", "Ctrl+u"),
            ],
            OTHER,
        );
        // switcher keeps Ctrl+u; toggle_room_list goes back to Ctrl+b, which
        // pushes attach back to Ctrl+u, which pushes switcher back too.
        assert_eq!(dropped, 3);
        assert!(map.is_default());
    }

    #[test]
    fn no_two_rows_ever_share_a_chord() {
        // A fixed pseudo-random walk over set, swap, clear and reset.
        let chords: Vec<Chord> = [
            "Ctrl+k",
            "Ctrl+u",
            "Ctrl+j",
            "Alt+ArrowDown",
            "Ctrl+Shift+m",
            "Ctrl+b",
            "F5",
            "Ctrl+,",
            "Alt+ArrowUp",
            "Ctrl+=",
            "Ctrl+0",
            "Super+k",
        ]
        .iter()
        .map(|text| chord(text))
        .collect();
        for platform in [OTHER, MAC] {
            let mut map = Keymap::new(platform);
            let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
            let mut next = |n: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                usize::try_from(seed % n as u64).expect("small")
            };
            for _ in 0..2000 {
                let (shortcut, _) = REBINDABLE[next(REBINDABLE.len())];
                let picked = chords[next(chords.len())];
                let _ = match next(5) {
                    0 => map.set(shortcut, picked),
                    1 => map.swap(shortcut, picked),
                    2 => map.clear(shortcut),
                    3 => map.reset(shortcut),
                    _ => {
                        if next(20) == 0 {
                            map.reset_all();
                        }
                        Ok(())
                    }
                };
                assert_eq!(map.shared_chord(), None);
                let reloaded = Keymap::from_saved(map.saved(), platform);
                assert_eq!(reloaded, (map.clone(), 0));
            }
        }
    }
}

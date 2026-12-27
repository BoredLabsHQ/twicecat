//! Account settings go to the core as commands; the local ones ([`UiSettings`]) live in this
//! device's `settings.json`, apply at once and are written off the UI thread. Display names and
//! keywords are user content and never reach `Debug` or a log.

use std::borrow::Cow;
use std::fmt;
use std::sync::{Arc, Mutex};

use iced::Task;
use twicecat_core::api::{
    Command, DensityChoice, MediaBytes, MessageText, NotificationSettingsView, OwnProfileView,
    RoomListChoice, RoomNotificationModeView, SpacesRailChoice, ThemeChoice, ThemeName, UiSettings,
};
use twicecat_core::paths::DataPaths;

use crate::blocking;
use crate::media::SavePath;
use crate::rooms::{AvatarRefusal, AvatarUpload, read_avatar_file};
use crate::sessions::SessionsMessage;
use crate::state::{App, Message, Screen};
use crate::text_safety::one_line_capped;
use crate::themes::{self, Loaded};
use twicecat_core::api::input::{MAX_KEYWORD_CHARS, MAX_KEYWORDS, MAX_NAME_CHARS, has_unsafe_char};

pub const NAME_INPUT_ID: &str = "settings-name-input";
pub const KEYWORD_INPUT_ID: &str = "settings-keyword-input";

/// How many events that disagree with a mode the user just picked are taken for late echoes.
pub const MAX_STALE_EVENTS: u8 = 3;

pub const SESSIONS_LINE: &str = "See where you are signed in, which sessions are verified, and sign out of the ones you do not use.";
/// SIL OFL 1.1 asks for the notice.
pub const INTER_ATTRIBUTION: &str =
    "Inter typeface \u{a9} 2016 The Inter Project Authors, SIL Open Font License 1.1.";
pub const INTER_NOTICES: &str = "The licence text is in OFL.txt in the source (crates/app/assets/fonts/inter) and in THIRD-PARTY-NOTICES.md; see also https://openfontlicense.org";
pub fn drag_and_drop_note(keymap: &crate::keymap::Keymap) -> String {
    format!(
        "Dragging files into the window does not work on a native Wayland window (an upstream limit). Use {} or paste instead.",
        keymap.with_keys("Attach", crate::keys::Shortcut::Attach)
    )
}

/// The words are fixed; they never repeat the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsError {
    NameEmpty,
    NameTooLong,
    NameUnsafe,
    KeywordTooLong,
    KeywordUnsafe,
    TooManyKeywords,
    Picture(AvatarRefusal),
    ProfileFailed,
    NotificationFailed,
    SaveFailed,
    ThemesFolderFailed,
    SidebarResetFailed,
}

impl SettingsError {
    pub fn text(self) -> Cow<'static, str> {
        let fixed = match self {
            Self::NameTooLong => {
                return format!("A display name has at most {MAX_NAME_CHARS} characters.").into();
            }
            Self::KeywordTooLong => {
                return format!("A keyword has at most {MAX_KEYWORD_CHARS} characters.").into();
            }
            Self::TooManyKeywords => {
                return format!(
                    "You have the most keywords the account can hold ({MAX_KEYWORDS})."
                )
                .into();
            }
            Self::NameEmpty => "Enter a display name.",
            Self::NameUnsafe => "A display name cannot contain control characters.",
            Self::KeywordUnsafe => "A keyword cannot contain control characters.",
            Self::Picture(refusal) => refusal.text(),
            Self::ProfileFailed => "Your profile could not be changed.",
            Self::NotificationFailed => "The notification setting could not be changed.",
            Self::SaveFailed => "The settings could not be saved on this device.",
            Self::ThemesFolderFailed => "The themes folder could not be opened.",
            Self::SidebarResetFailed => {
                "The saved sidebar layout could not be removed from this device."
            }
        };
        Cow::Borrowed(fixed)
    }
}

pub fn check_display_name(raw: &str) -> Result<String, SettingsError> {
    let name = raw.trim();
    let count = name.chars().count();
    if count == 0 {
        return Err(SettingsError::NameEmpty);
    }
    if count > MAX_NAME_CHARS {
        return Err(SettingsError::NameTooLong);
    }
    if has_unsafe_char(name, false) {
        return Err(SettingsError::NameUnsafe);
    }
    Ok(name.to_owned())
}

/// `Ok(None)` for a blank field. `already_there`: adding a keyword again changes nothing, so it
/// is allowed at the limit.
pub fn check_keyword(
    raw: &str,
    existing: usize,
    already_there: bool,
) -> Result<Option<String>, SettingsError> {
    let keyword = raw.trim();
    if keyword.is_empty() {
        return Ok(None);
    }
    if keyword.chars().count() > MAX_KEYWORD_CHARS {
        return Err(SettingsError::KeywordTooLong);
    }
    if has_unsafe_char(keyword, false) {
        return Err(SettingsError::KeywordUnsafe);
    }
    if !already_there && existing >= MAX_KEYWORDS {
        return Err(SettingsError::TooManyKeywords);
    }
    Ok(Some(keyword.to_owned()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultChoice {
    AllMessages,
    MentionsAndKeywords,
    Mute,
}

impl DefaultChoice {
    pub const ALL: [Self; 3] = [Self::AllMessages, Self::MentionsAndKeywords, Self::Mute];

    pub fn from_mode(mode: RoomNotificationModeView) -> Self {
        match mode {
            RoomNotificationModeView::AllMessages => Self::AllMessages,
            RoomNotificationModeView::MentionsAndKeywords => Self::MentionsAndKeywords,
            RoomNotificationModeView::Mute => Self::Mute,
        }
    }

    pub fn mode(self) -> RoomNotificationModeView {
        match self {
            Self::AllMessages => RoomNotificationModeView::AllMessages,
            Self::MentionsAndKeywords => RoomNotificationModeView::MentionsAndKeywords,
            Self::Mute => RoomNotificationModeView::Mute,
        }
    }
}

impl fmt::Display for DefaultChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllMessages => "All messages",
            Self::MentionsAndKeywords => "Mentions and keywords",
            Self::Mute => "Nothing",
        })
    }
}

/// A default mode the user picked that the core has not confirmed.
///
/// The SDK replaces its whole push-rule cache on every echo from sync, so a late echo of an
/// earlier setting can follow the event of the latest one. The pick is shown until an event
/// agrees with it or [`MAX_STALE_EVENTS`] disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingMode {
    pub mode: RoomNotificationModeView,
    /// How many events carried another mode.
    pub stale: u8,
}

impl PendingMode {
    fn new(mode: RoomNotificationModeView) -> Self {
        Self { mode, stale: 0 }
    }

    /// `None` once the pick is settled.
    fn observe(self, reported: RoomNotificationModeView) -> Option<Self> {
        if reported == self.mode {
            return None;
        }
        let stale = self.stale + 1;
        (stale < MAX_STALE_EVENTS).then_some(Self { stale, ..self })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ProfileSummary {
    pub display_name: Option<String>,
    pub has_avatar: bool,
}

// The display name is user content.
impl fmt::Debug for ProfileSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfileSummary")
            .field("has_avatar", &self.has_avatar)
            .finish_non_exhaustive()
    }
}

pub struct SettingsModel {
    pub open: bool,
    pub page: SettingsPage,
    pub name: MessageText,
    pub name_edited: bool,
    pub profile: Option<ProfileSummary>,
    /// The picture is being chosen or read.
    pub avatar_busy: bool,
    pub profile_pending: bool,
    pub keyword_input: MessageText,
    pub pending_group: Option<PendingMode>,
    pub pending_dm: Option<PendingMode>,
    pub error: Option<SettingsError>,
    pub reset_sidebar_ask: bool,
}

impl Default for SettingsModel {
    fn default() -> Self {
        Self {
            open: false,
            page: SettingsPage::default(),
            name: MessageText::from(""),
            name_edited: false,
            profile: None,
            avatar_busy: false,
            profile_pending: false,
            keyword_input: MessageText::from(""),
            pending_group: None,
            pending_dm: None,
            error: None,
            reset_sidebar_ask: false,
        }
    }
}

// The name and keyword fields stay out of `Debug`.
impl fmt::Debug for SettingsModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsModel")
            .field("open", &self.open)
            .field("page", &self.page)
            .field("name_edited", &self.name_edited)
            .field("profile", &self.profile)
            .field("avatar_busy", &self.avatar_busy)
            .field("profile_pending", &self.profile_pending)
            .field("error", &self.error)
            .field("reset_sidebar_ask", &self.reset_sidebar_ask)
            .finish_non_exhaustive()
    }
}

impl SettingsModel {
    /// Fills the name field unless the user is editing it.
    pub fn set_profile(&mut self, view: &OwnProfileView) {
        self.profile_pending = false;
        if !self.name_edited {
            self.name = MessageText::from(view.display_name.clone().unwrap_or_default());
        }
        self.profile = Some(ProfileSummary {
            display_name: view.display_name.clone(),
            has_avatar: view.avatar.is_some(),
        });
    }

    pub fn observe(&mut self, settings: &NotificationSettingsView) {
        self.pending_group = self
            .pending_group
            .and_then(|p| p.observe(settings.group_default));
        self.pending_dm = self.pending_dm.and_then(|p| p.observe(settings.dm_default));
    }

    /// The user's pick until the core confirms it, else what the core reported.
    pub fn shown_default(
        &self,
        settings: Option<&NotificationSettingsView>,
        one_to_one: bool,
    ) -> Option<RoomNotificationModeView> {
        let (pending, reported) = if one_to_one {
            (self.pending_dm, settings.map(|s| s.dm_default))
        } else {
            (self.pending_group, settings.map(|s| s.group_default))
        };
        pending.map(|p| p.mode).or(reported)
    }
}

pub trait SettingsStore: Send {
    /// Yields whether it worked.
    fn save(&self, settings: UiSettings) -> Task<bool>;
}

/// The default, so tests never touch the disk.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSettingsStore;

impl SettingsStore for NoSettingsStore {
    fn save(&self, _settings: UiSettings) -> Task<bool> {
        Task::none()
    }
}

/// Saves run on [`blocking`] threads, which can overtake one another: each job writes the newest
/// settings, under one lock, so the file always ends up with the last change.
#[derive(Debug, Clone)]
pub struct DiskSettings {
    paths: DataPaths,
    latest: Arc<Mutex<UiSettings>>,
    writing: Arc<Mutex<()>>,
}

impl DiskSettings {
    pub fn new(paths: DataPaths) -> Self {
        Self {
            paths,
            latest: Arc::new(Mutex::new(UiSettings::default())),
            writing: Arc::new(Mutex::new(())),
        }
    }
}

fn unpoisoned<T>(result: std::sync::LockResult<T>) -> T {
    result.unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl SettingsStore for DiskSettings {
    fn save(&self, settings: UiSettings) -> Task<bool> {
        *unpoisoned(self.latest.lock()) = settings;
        let (paths, latest, writing) = (
            self.paths.clone(),
            self.latest.clone(),
            self.writing.clone(),
        );
        Task::future(async move {
            blocking::run(move || {
                let _guard = unpoisoned(writing.lock());
                let newest = unpoisoned(latest.lock()).clone();
                paths.write_settings(&newest).is_ok()
            })
            .await
            .unwrap_or(false)
        })
    }
}

pub use twicecat_core::api::input::{MAX_TEXT_SCALE, MIN_TEXT_SCALE, TEXT_SCALE_STEP};
pub const DEFAULT_TEXT_SCALE: u16 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
    Reset,
}

impl Zoom {
    pub fn apply(self, percent: u16) -> u16 {
        match self {
            Self::In => (percent + TEXT_SCALE_STEP).min(MAX_TEXT_SCALE),
            Self::Out => percent.saturating_sub(TEXT_SCALE_STEP).max(MIN_TEXT_SCALE),
            Self::Reset => DEFAULT_TEXT_SCALE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DensityOption(pub DensityChoice);

impl DensityOption {
    pub const ALL: [Self; 2] = [
        Self(DensityChoice::Comfortable),
        Self(DensityChoice::Compact),
    ];
}

impl fmt::Display for DensityOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            DensityChoice::Comfortable => "Comfortable",
            DensityChoice::Compact => "Compact",
        })
    }
}

/// `None` is the built-in Twicecat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeOption(pub Option<ThemeName>);

impl fmt::Display for ThemeOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            None => f.write_str("Twicecat (default)"),
            Some(name) => f.write_str(name.as_str()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomListOption(pub RoomListChoice);

impl RoomListOption {
    pub const ALL: [Self; 2] = [Self(RoomListChoice::Expanded), Self(RoomListChoice::Rail)];
}

impl fmt::Display for RoomListOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            RoomListChoice::Expanded => "Expanded",
            RoomListChoice::Rail => "Collapsed to a rail",
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SettingsPage {
    #[default]
    Profile,
    Appearance,
    Notifications,
    /// The basics; the advanced switch lists the audio pages under it.
    VoiceAudio,
    /// One of the audio pages; which one is `App::audio_ui.page`. Not in [`Self::ALL`].
    AudioDetail,
    Video,
    Keyboard,
    Sessions,
    About,
}

impl SettingsPage {
    pub const ALL: [Self; 8] = [
        Self::Profile,
        Self::Appearance,
        Self::Notifications,
        Self::VoiceAudio,
        Self::Video,
        Self::Keyboard,
        Self::Sessions,
        Self::About,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Profile => "Profile",
            Self::Appearance => "Appearance",
            Self::Notifications => "Notifications",
            Self::VoiceAudio | Self::AudioDetail => "Voice & audio",
            Self::Video => "Video",
            Self::Keyboard => "Keyboard",
            Self::Sessions => "Sessions",
            Self::About => "About",
        }
    }

    /// The place in [`Self::ALL`]; an audio page counts as Voice & audio.
    pub fn index(self) -> usize {
        let top = if self == Self::AudioDetail {
            Self::VoiceAudio
        } else {
            self
        };
        Self::ALL
            .iter()
            .position(|p| *p == top)
            .expect("every page is in ALL")
    }

    pub const fn is_audio(self) -> bool {
        matches!(self, Self::VoiceAudio | Self::AudioDetail)
    }

    /// The messages the page's controls send, by [`SettingsMessage::name`]; a test checks them.
    pub const fn sends(self) -> &'static [&'static str] {
        match self {
            Self::Profile => &["NameInput", "SaveName", "ChooseAvatar", "RemoveAvatar"],
            Self::Appearance => &[
                "ThemePicked",
                "ReloadThemes",
                "OpenThemesFolder",
                "Theme",
                "Density",
                "RoomList",
                "Zoom",
                "ResetSidebarAsk",
                "ResetSidebarCancel",
                "ResetSidebarConfirm",
            ],
            Self::Notifications => &[
                "DefaultMode",
                "KeywordInput",
                "AddKeyword",
                "RemoveKeyword",
                "DesktopNotifications",
                "ShowMessageContent",
                "TrayBadge",
            ],
            // These pages send `Message::Audio` and `Message::VideoSettings`.
            Self::VoiceAudio | Self::AudioDetail | Self::Video | Self::Keyboard | Self::About => {
                &[]
            }
            Self::Sessions => &["OpenSessions"],
        }
    }
}

#[derive(Debug, Clone)]
pub enum SettingsMessage {
    Open,
    Close,
    Page(SettingsPage),
    OpenSessions,
    Advanced(bool),
    NameInput(MessageText),
    SaveName,
    ChooseAvatar,
    /// `None` when cancelled.
    AvatarPicked(Option<SavePath>),
    AvatarReady(Result<Box<AvatarUpload>, AvatarRefusal>),
    RemoveAvatar,
    DefaultMode {
        one_to_one: bool,
        mode: RoomNotificationModeView,
    },
    KeywordInput(MessageText),
    AddKeyword,
    RemoveKeyword(MessageText),
    DesktopNotifications(bool),
    ShowMessageContent(bool),
    TrayBadge(bool),
    /// `None` is the built-in Twicecat.
    ThemePicked(Option<ThemeName>),
    ReloadThemes,
    /// `None` when the reading thread failed.
    ThemesLoaded(Option<Loaded>),
    OpenThemesFolder,
    ThemesFolderOpened(bool),
    /// For a theme that has both looks.
    Theme(ThemeChoice),
    Density(DensityChoice),
    RoomList(RoomListChoice),
    Zoom(Zoom),
    Saved(bool),
    ResetSidebarAsk,
    ResetSidebarCancel,
    ResetSidebarConfirm,
    /// An answer for another account is ignored.
    SidebarReset(crate::sidebar_store::ResetAnswer),
}

impl SettingsMessage {
    /// The match is exhaustive on purpose: a new message cannot be added without a name, and a
    /// test then asks for its page.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Close => "Close",
            Self::Page(_) => "Page",
            Self::OpenSessions => "OpenSessions",
            Self::Advanced(_) => "Advanced",
            Self::NameInput(_) => "NameInput",
            Self::SaveName => "SaveName",
            Self::ChooseAvatar => "ChooseAvatar",
            Self::AvatarPicked(_) => "AvatarPicked",
            Self::AvatarReady(_) => "AvatarReady",
            Self::RemoveAvatar => "RemoveAvatar",
            Self::DefaultMode { .. } => "DefaultMode",
            Self::KeywordInput(_) => "KeywordInput",
            Self::AddKeyword => "AddKeyword",
            Self::RemoveKeyword(_) => "RemoveKeyword",
            Self::DesktopNotifications(_) => "DesktopNotifications",
            Self::ShowMessageContent(_) => "ShowMessageContent",
            Self::TrayBadge(_) => "TrayBadge",
            Self::ThemePicked(_) => "ThemePicked",
            Self::ReloadThemes => "ReloadThemes",
            Self::ThemesLoaded(_) => "ThemesLoaded",
            Self::OpenThemesFolder => "OpenThemesFolder",
            Self::ThemesFolderOpened(_) => "ThemesFolderOpened",
            Self::Theme(_) => "Theme",
            Self::Density(_) => "Density",
            Self::RoomList(_) => "RoomList",
            Self::Zoom(_) => "Zoom",
            Self::Saved(_) => "Saved",
            Self::ResetSidebarAsk => "ResetSidebarAsk",
            Self::ResetSidebarCancel => "ResetSidebarCancel",
            Self::ResetSidebarConfirm => "ResetSidebarConfirm",
            Self::SidebarReset(_) => "SidebarReset",
        }
    }

    /// Kept by hand beside [`Self::name`].
    pub const ALL_NAMES: [&'static str; 32] = [
        "Open",
        "Close",
        "Page",
        "OpenSessions",
        "Advanced",
        "NameInput",
        "SaveName",
        "ChooseAvatar",
        "AvatarPicked",
        "AvatarReady",
        "RemoveAvatar",
        "DefaultMode",
        "KeywordInput",
        "AddKeyword",
        "RemoveKeyword",
        "DesktopNotifications",
        "ShowMessageContent",
        "TrayBadge",
        "ThemePicked",
        "ReloadThemes",
        "ThemesLoaded",
        "OpenThemesFolder",
        "ThemesFolderOpened",
        "Theme",
        "Density",
        "RoomList",
        "Zoom",
        "Saved",
        "ResetSidebarAsk",
        "ResetSidebarCancel",
        "ResetSidebarConfirm",
        "SidebarReset",
    ];

    /// The messages of the card itself, on every page.
    pub const CARD_WIDE: [&'static str; 3] = ["Close", "Page", "Advanced"];

    pub const NOT_FROM_A_CONTROL: [&'static str; 7] = [
        "Open",
        "AvatarPicked",
        "AvatarReady",
        "ThemesLoaded",
        "ThemesFolderOpened",
        "Saved",
        "SidebarReset",
    ];
}

impl App {
    pub(crate) fn audio_pages_listed(&self) -> bool {
        self.ui_settings.advanced_settings
    }

    fn other_modal_open(&self) -> bool {
        self.sessions.open
            || self.verification.is_some()
            || self.calls.card().is_some()
            || self.uploads.dialog.is_some()
            || self.media.viewer.is_some()
            || self.rooms_ui.overlay_open()
            || self.security.visible() != crate::security::Visible::Nothing
    }

    /// The layout is loaded; a newer or foreign file is never touched.
    pub fn sidebar_reset_allowed(&self) -> bool {
        self.sidebar.can_change()
    }

    pub fn settings_open(&self) -> bool {
        self.settings_ui.open
    }

    pub(crate) fn on_own_profile(&mut self, view: &OwnProfileView) {
        self.settings_ui.set_profile(view);
    }

    pub(crate) fn on_profile_failed(&mut self) {
        let ui = &mut self.settings_ui;
        ui.profile_pending = false;
        ui.avatar_busy = false;
        ui.error = Some(SettingsError::ProfileFailed);
    }

    pub(crate) fn on_account_notification_failed(&mut self) {
        let ui = &mut self.settings_ui;
        ui.pending_group = None;
        ui.pending_dm = None;
        ui.error = Some(SettingsError::NotificationFailed);
    }

    pub(crate) fn on_notification_settings(&mut self, settings: NotificationSettingsView) {
        self.settings_ui.observe(&settings);
        self.notification_settings = Some(settings);
    }

    pub(crate) fn on_settings(&mut self, message: SettingsMessage) -> Task<Message> {
        use SettingsMessage as M;
        match message {
            M::Open => self.open_settings_screen(),
            M::Close => {
                self.settings_ui.open = false;
                self.settings_ui.error = None;
                self.after_settings_page()
            }
            M::Page(page) => {
                if self.settings_ui.open {
                    // A key pressed on another page would become the binding unseen.
                    self.stop_capture();
                    self.settings_ui.page = match page {
                        SettingsPage::AudioDetail if !self.ui_settings.advanced_settings => {
                            SettingsPage::VoiceAudio
                        }
                        other => other,
                    };
                }
                self.after_settings_page()
            }
            M::Advanced(on) => {
                if !on && self.settings_ui.page == SettingsPage::AudioDetail {
                    self.stop_capture();
                    self.settings_ui.page = SettingsPage::VoiceAudio;
                }
                self.change_local(|s| &mut s.advanced_settings, on)
            }
            M::OpenSessions => {
                if !self.settings_ui.open {
                    return Task::none();
                }
                self.settings_ui.open = false;
                self.settings_ui.error = None;
                let left = self.after_settings_page();
                Task::batch([left, self.on_sessions(SessionsMessage::Open)])
            }
            M::NameInput(name) => {
                let ui = &mut self.settings_ui;
                ui.name = name;
                ui.name_edited = true;
                ui.error = None;
                Task::none()
            }
            M::SaveName => self.save_display_name(),
            M::ChooseAvatar => self.choose_own_avatar(),
            M::AvatarPicked(path) => self.own_avatar_picked(path),
            M::AvatarReady(result) => self.own_avatar_ready(result),
            M::RemoveAvatar => {
                let ui = &mut self.settings_ui;
                let has_avatar = ui.profile.as_ref().is_some_and(|p| p.has_avatar);
                if !has_avatar || ui.avatar_busy || ui.profile_pending {
                    return Task::none();
                }
                ui.profile_pending = true;
                ui.error = None;
                self.send(Command::RemoveAvatar)
            }
            M::DefaultMode { one_to_one, mode } => self.choose_default(one_to_one, mode),
            M::KeywordInput(input) => {
                let ui = &mut self.settings_ui;
                ui.keyword_input = input;
                ui.error = None;
                Task::none()
            }
            M::AddKeyword => self.add_keyword(),
            M::RemoveKeyword(keyword) => {
                let known = self
                    .notification_settings
                    .as_ref()
                    .is_some_and(|s| s.keywords.iter().any(|k| k == keyword.expose()));
                if !known {
                    return Task::none();
                }
                self.send(Command::RemoveKeyword {
                    keyword: keyword.expose().to_owned(),
                })
            }
            M::DesktopNotifications(on) => self.change_local(|s| &mut s.desktop_notifications, on),
            M::ShowMessageContent(on) => self.change_local(|s| &mut s.show_message_content, on),
            M::TrayBadge(on) => {
                let task = self.change_local(|s| &mut s.tray_badge, on);
                self.tray.refresh(self.ui_settings.tray_badge);
                task
            }
            M::ThemePicked(name) => {
                if self.ui_settings.theme_name == name {
                    return Task::none();
                }
                self.ui_settings.theme_name = name;
                self.save_local()
            }
            M::ResetSidebarAsk => {
                if self.settings_ui.open && self.sidebar_reset_allowed() {
                    self.settings_ui.reset_sidebar_ask = true;
                    self.settings_ui.error = None;
                }
                Task::none()
            }
            M::ResetSidebarCancel => {
                self.settings_ui.reset_sidebar_ask = false;
                Task::none()
            }
            M::ResetSidebarConfirm => self.reset_sidebar(),
            M::SidebarReset(answer) => {
                use crate::sidebar_store::ResetOutcome;
                // An overtaken reset is no failure: the file correctly holds the newer layout.
                if self.user_id.as_ref() == Some(&answer.account)
                    && answer.outcome == ResetOutcome::Failed
                {
                    self.settings_ui.error = Some(SettingsError::SidebarResetFailed);
                }
                Task::none()
            }
            M::ReloadThemes => self.reload_themes(),
            M::ThemesLoaded(loaded) => {
                self.themes_loading = false;
                // A failed load keeps the list, or leaves an empty one if there was none.
                match loaded {
                    Some(loaded) => self.themes = Some(loaded),
                    None => {
                        self.themes.get_or_insert_with(Loaded::default);
                    }
                }
                Task::none()
            }
            M::OpenThemesFolder => self.open_themes_folder(),
            M::ThemesFolderOpened(ok) => {
                if !ok {
                    self.settings_ui.error = Some(SettingsError::ThemesFolderFailed);
                }
                Task::none()
            }
            M::Theme(choice) => {
                if self.ui_settings.theme == choice {
                    return Task::none();
                }
                self.ui_settings.theme = choice;
                self.save_local()
            }
            M::Density(choice) => {
                if self.ui_settings.density == choice {
                    return Task::none();
                }
                let before = self.room_row_height();
                self.ui_settings.density = choice;
                let rows = self.keep_list_place(before);
                // The measured rows are stale; the place, an offset from the bottom, stays.
                let density = self.density();
                self.timeline.set_density(density);
                if let Some(panel) = self.threads.panel.as_mut() {
                    panel.timeline.set_density(density);
                }
                Task::batch([rows, self.save_local()])
            }
            M::RoomList(choice) => {
                if self.ui_settings.room_list == choice {
                    return Task::none();
                }
                let before = self.room_row_height();
                self.ui_settings.room_list = choice;
                let rows = self.keep_list_place(before);
                Task::batch([rows, self.save_local()])
            }
            M::Zoom(zoom) => {
                let percent = zoom.apply(self.ui_settings.text_scale_percent);
                if percent == self.ui_settings.text_scale_percent {
                    return Task::none();
                }
                self.ui_settings.text_scale_percent = percent;
                Task::batch([self.save_local(), self.cap_window_size()])
            }
            M::Saved(ok) => {
                if !ok {
                    self.settings_ui.error = Some(SettingsError::SaveFailed);
                }
                Task::none()
            }
        }
    }

    fn open_settings_screen(&mut self) -> Task<Message> {
        if self.screen != Screen::Main || self.settings_ui.open || self.other_modal_open() {
            return Task::none();
        }
        let ui = &mut self.settings_ui;
        ui.open = true;
        ui.page = SettingsPage::Profile;
        ui.error = None;
        // Focus moves off the composer, under the screen.
        iced::widget::operation::focus(NAME_INPUT_ID)
    }

    /// Opens Settings if need be.
    pub(crate) fn show_settings_page(&mut self, page: SettingsPage) -> Task<Message> {
        if self.screen != Screen::Main {
            return Task::none();
        }
        if !self.settings_ui.open {
            if self.other_modal_open() {
                return Task::none();
            }
            self.settings_ui.open = true;
            self.settings_ui.error = None;
        }
        self.settings_ui.page = page;
        self.after_settings_page()
    }

    /// The pages that hold live controls start or stop being live.
    pub(crate) fn after_settings_page(&mut self) -> Task<Message> {
        self.settings_ui.reset_sidebar_ask = false;
        let ui = &self.settings_ui;
        let (open, page) = (ui.open, ui.page);
        // A key pressed on another page would become a shortcut unseen.
        if !(open && page == SettingsPage::Keyboard) {
            self.stop_shortcut_capture();
        }
        Task::batch([
            self.audio_inline(open && page.is_audio()),
            self.video_inline(open && page == SettingsPage::Video),
        ])
    }

    /// Only the question can confirm. Nothing happens for a layout that is not loaded or for a
    /// protected file.
    fn reset_sidebar(&mut self) -> Task<Message> {
        if !std::mem::take(&mut self.settings_ui.reset_sidebar_ask) {
            return Task::none();
        }
        match self.sidebar.reset(&*self.sidebar_store) {
            Ok(done) => {
                self.settings_ui.error = None;
                let account = self.user_id.clone();
                // Forget what was worked out from the folders and sections that are gone.
                self.sidebar_menu = None;
                self.clear_stale_rail_keys();
                match account {
                    Some(account) => done.map(move |outcome| {
                        Message::Settings(SettingsMessage::SidebarReset(
                            crate::sidebar_store::ResetAnswer::new(account.clone(), outcome),
                        ))
                    }),
                    None => Task::none(),
                }
            }
            Err(_) => Task::none(),
        }
    }

    fn save_display_name(&mut self) -> Task<Message> {
        let ui = &mut self.settings_ui;
        if !ui.name_edited || ui.profile_pending {
            return Task::none();
        }
        match check_display_name(ui.name.expose()) {
            Ok(name) => {
                ui.error = None;
                ui.name_edited = false;
                let unchanged = ui
                    .profile
                    .as_ref()
                    .is_some_and(|p| p.display_name.as_deref() == Some(name.as_str()));
                if unchanged {
                    return Task::none();
                }
                ui.profile_pending = true;
                self.send(Command::SetDisplayName { name })
            }
            Err(error) => {
                ui.error = Some(error);
                Task::none()
            }
        }
    }

    fn choose_own_avatar(&mut self) -> Task<Message> {
        let ui = &mut self.settings_ui;
        if ui.avatar_busy || ui.profile_pending {
            return Task::none();
        }
        ui.avatar_busy = true;
        ui.error = None;
        self.dialogs
            .pick_image()
            .map(|path| Message::Settings(SettingsMessage::AvatarPicked(path.map(SavePath::from))))
    }

    fn own_avatar_picked(&mut self, path: Option<SavePath>) -> Task<Message> {
        let ui = &mut self.settings_ui;
        if !ui.avatar_busy {
            return Task::none();
        }
        let Some(path) = path else {
            ui.avatar_busy = false;
            return Task::none();
        };
        let path = path.as_path().to_path_buf();
        Task::future(async move {
            let result = match blocking::run(move || read_avatar_file(&path)).await {
                Some(Ok(upload)) => Ok(Box::new(upload)),
                Some(Err(refusal)) => Err(refusal),
                None => Err(AvatarRefusal::Unreadable),
            };
            Message::Settings(SettingsMessage::AvatarReady(result))
        })
    }

    fn own_avatar_ready(
        &mut self,
        result: Result<Box<AvatarUpload>, AvatarRefusal>,
    ) -> Task<Message> {
        let ui = &mut self.settings_ui;
        if !ui.avatar_busy {
            return Task::none();
        }
        ui.avatar_busy = false;
        match result {
            Ok(upload) => {
                ui.profile_pending = true;
                let upload = *upload;
                self.send(Command::SetAvatar {
                    data: MediaBytes::from(upload.data),
                    mimetype: upload.mimetype.to_owned(),
                })
            }
            Err(refusal) => {
                ui.error = Some(SettingsError::Picture(refusal));
                Task::none()
            }
        }
    }

    fn choose_default(
        &mut self,
        one_to_one: bool,
        mode: RoomNotificationModeView,
    ) -> Task<Message> {
        let shown = self
            .settings_ui
            .shown_default(self.notification_settings.as_ref(), one_to_one);
        if shown == Some(mode) {
            return Task::none();
        }
        let ui = &mut self.settings_ui;
        ui.error = None;
        let pending = Some(PendingMode::new(mode));
        if one_to_one {
            ui.pending_dm = pending;
        } else {
            ui.pending_group = pending;
        }
        self.send(Command::SetDefaultNotificationMode { one_to_one, mode })
    }

    fn add_keyword(&mut self) -> Task<Message> {
        let (existing, already) = {
            let keywords = self
                .notification_settings
                .as_ref()
                .map(|s| s.keywords.as_slice())
                .unwrap_or_default();
            let typed = self.settings_ui.keyword_input.expose().trim();
            (keywords.len(), keywords.iter().any(|k| k == typed))
        };
        let ui = &mut self.settings_ui;
        match check_keyword(ui.keyword_input.expose(), existing, already) {
            Ok(None) => Task::none(),
            Ok(Some(keyword)) => {
                ui.keyword_input = MessageText::from("");
                ui.error = None;
                if already {
                    return Task::none();
                }
                self.send(Command::AddKeyword { keyword })
            }
            Err(error) => {
                ui.error = Some(error);
                Task::none()
            }
        }
    }

    /// Nothing is written when the flag already has the value.
    fn change_local(
        &mut self,
        field: impl FnOnce(&mut UiSettings) -> &mut bool,
        on: bool,
    ) -> Task<Message> {
        let slot = field(&mut self.ui_settings);
        if *slot == on {
            return Task::none();
        }
        *slot = on;
        self.save_local()
    }

    /// Keeps the first visible room at the top after the row height changed from `before`, and asks
    /// for what the new window needs. The scrollable itself only clamps its offset.
    pub(crate) fn keep_list_place(&mut self, before: f32) -> Task<Message> {
        let after = self.room_row_height();
        self.shown_row_height = after;
        if before <= 0.0 || (after - before).abs() < f32::EPSILON {
            return Task::none();
        }
        self.list_offset_y *= after / before;
        Task::batch([
            iced::widget::operation::scroll_to(
                crate::screens::room_list_pane::LIST_SCROLL_ID,
                iced::widget::scrollable::AbsoluteOffset {
                    x: None,
                    y: Some(self.list_offset_y),
                },
            ),
            self.after_list_change(),
        ])
    }

    pub fn scale_factor(&self) -> f32 {
        f32::from(self.ui_settings.text_scale_percent) / 100.0
    }

    /// The built-in theme first, then the custom ones by name; a light and dark pair is one entry.
    pub fn theme_options(&self) -> Vec<ThemeOption> {
        let mut names: Vec<ThemeName> = self
            .themes
            .iter()
            .flat_map(|loaded| &loaded.themes)
            .filter_map(|t| ThemeName::try_from(t.name.as_str()).ok())
            .collect();
        names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        names.dedup();
        std::iter::once(ThemeOption(None))
            .chain(names.into_iter().map(|n| ThemeOption(Some(n))))
            .collect()
    }

    /// The stored theme when it loaded (spelled as the file has it), else the built-in one.
    pub fn selected_theme_option(&self) -> ThemeOption {
        let loaded = self.themes.as_ref().and_then(|loaded| {
            let stored = self.ui_settings.theme_name?;
            loaded
                .themes
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(stored.as_str()))
                .and_then(|t| ThemeName::try_from(t.name.as_str()).ok())
        });
        ThemeOption(loaded)
    }

    pub(crate) fn reload_themes(&mut self) -> Task<Message> {
        if self.themes_loading {
            return Task::none();
        }
        self.themes_loading = true;
        let dir = self.data_paths.themes_dir().to_path_buf();
        Task::perform(themes::load_off_thread(dir), |loaded| {
            Message::Settings(SettingsMessage::ThemesLoaded(loaded))
        })
    }

    fn open_themes_folder(&mut self) -> Task<Message> {
        let paths = self.data_paths.clone();
        Task::perform(
            async move {
                blocking::run(move || {
                    paths
                        .create_themes_dir()
                        .is_ok_and(|dir| crate::dialogs::open_folder(&dir))
                })
                .await
                .unwrap_or(false)
            },
            |ok| Message::Settings(SettingsMessage::ThemesFolderOpened(ok)),
        )
    }

    pub fn set_keymap(&mut self, keymap: crate::keymap::Keymap) -> Task<Message> {
        self.ui_settings.shortcuts = keymap.saved();
        self.keymap = keymap;
        self.save_local()
    }

    pub(crate) fn save_local(&mut self) -> Task<Message> {
        self.settings_ui.error = None;
        self.settings_store
            .save(self.ui_settings.clone())
            .map(|ok| Message::Settings(SettingsMessage::Saved(ok)))
    }

    pub(crate) fn toggle_spaces_rail(&mut self) -> Task<Message> {
        self.ui_settings.spaces_rail = match self.ui_settings.spaces_rail {
            SpacesRailChoice::Expanded => SpacesRailChoice::Collapsed,
            SpacesRailChoice::Collapsed => SpacesRailChoice::Expanded,
        };
        self.save_local()
    }

    /// Each keyword as drawn, with the text to send back on **Remove**.
    pub fn keyword_rows(&self) -> Vec<(String, MessageText)> {
        self.notification_settings
            .as_ref()
            .map(|s| {
                s.keywords
                    .iter()
                    .take(MAX_KEYWORDS)
                    .map(|k| {
                        (
                            one_line_capped(k, MAX_KEYWORD_CHARS),
                            MessageText::from(k.clone()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
pub use fake::RecordingSettings;

#[cfg(test)]
mod fake {
    use super::*;

    /// A fake store that records every write and writes nothing.
    #[derive(Debug, Clone, Default)]
    pub struct RecordingSettings {
        /// The settings handed to the store so far.
        pub saved: Arc<Mutex<Vec<UiSettings>>>,
    }

    impl SettingsStore for RecordingSettings {
        fn save(&self, settings: UiSettings) -> Task<bool> {
            self.saved.lock().expect("test mutex").push(settings);
            Task::none()
        }
    }
}

//! Notifications, rooms, members, the user's profile, spaces, threads and local
//! settings.
//!
//! Names, topics, keywords and previews are user content: every `Debug` impl
//! that could print them hides them.

use std::fmt;

use super::{AvatarId, EventId, MessageText, RoomId, UserId};

/// Of a member list; the rest is reported as truncated.
pub const MAX_MEMBERS: usize = 5000;

/// Printed as a length only.
pub(super) struct Hidden(usize);

impl fmt::Debug for Hidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<redacted, {} bytes>", self.0)
    }
}

pub(super) fn hide(s: &str) -> Hidden {
    Hidden(s.len())
}

pub(super) fn hide_opt(s: &Option<String>) -> Option<Hidden> {
    s.as_deref().map(hide)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationKind {
    Message,
    /// Mentions the user or matches a keyword.
    Mention,
    Invite,
    /// Still encrypted when the push rules ran.
    Encrypted,
}

/// A notification to show. `Debug` hides the preview and the names.
#[derive(Clone, PartialEq, Eq)]
pub struct NotificationView {
    pub room_id: RoomId,
    pub event_id: EventId,
    pub room_name: String,
    pub sender: UserId,
    pub sender_name: Option<String>,
    pub is_dm: bool,
    pub kind: NotificationKind,
    /// The start of the message text, without formatting.
    pub preview: Option<MessageText>,
}

impl fmt::Debug for NotificationView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotificationView")
            .field("room_id", &self.room_id)
            .field("event_id", &self.event_id)
            .field("room_name", &hide(&self.room_name))
            .field("sender", &self.sender)
            .field("sender_name", &hide_opt(&self.sender_name))
            .field("is_dm", &self.is_dm)
            .field("kind", &self.kind)
            .field("preview", &self.preview.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomNotificationModeView {
    AllMessages,
    MentionsAndKeywords,
    Mute,
}

/// `Debug` hides the keywords.
#[derive(Clone, PartialEq, Eq)]
pub struct NotificationSettingsView {
    pub group_default: RoomNotificationModeView,
    pub dm_default: RoomNotificationModeView,
    pub keywords: Vec<String>,
}

impl fmt::Debug for NotificationSettingsView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotificationSettingsView")
            .field("group_default", &self.group_default)
            .field("dm_default", &self.dm_default)
            .field("keywords", &self.keywords.len())
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum RoomVisibility {
    Private,
    /// The alias local part: no `#`, no server.
    Public {
        alias: String,
    },
}

impl fmt::Debug for RoomVisibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Private => f.write_str("Private"),
            Self::Public { alias } => f
                .debug_struct("Public")
                .field("alias", &hide(alias))
                .finish(),
        }
    }
}

/// A room to create. `Debug` hides the name, topic and alias.
#[derive(Clone, PartialEq, Eq)]
pub struct CreateRoomRequest {
    /// 1-255 characters.
    pub name: String,
    pub topic: Option<String>,
    pub encrypted: bool,
    pub visibility: RoomVisibility,
    pub invitees: Vec<UserId>,
}

impl fmt::Debug for CreateRoomRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateRoomRequest")
            .field("name", &hide(&self.name))
            .field("topic", &hide_opt(&self.topic))
            .field("encrypted", &self.encrypted)
            .field("visibility", &self.visibility)
            .field("invitees", &self.invitees)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomPermissions {
    pub can_set_name: bool,
    pub can_set_topic: bool,
    pub can_set_avatar: bool,
    pub can_enable_encryption: bool,
    pub can_invite: bool,
}

/// `Debug` hides the name, topic and alias.
#[derive(Clone, PartialEq, Eq)]
pub struct RoomDetailsView {
    pub room_id: RoomId,
    pub name: String,
    pub topic: Option<String>,
    pub avatar: Option<AvatarId>,
    pub is_encrypted: bool,
    pub alias: Option<String>,
    pub permissions: RoomPermissions,
}

impl fmt::Debug for RoomDetailsView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoomDetailsView")
            .field("room_id", &self.room_id)
            .field("name", &hide(&self.name))
            .field("topic", &hide_opt(&self.topic))
            .field("avatar", &self.avatar)
            .field("is_encrypted", &self.is_encrypted)
            .field("alias", &hide_opt(&self.alias))
            .field("permissions", &self.permissions)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerLevelView {
    /// The room's creator, who has unlimited power.
    Creator,
    Level(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Creator,
    /// Level 100 or more.
    Admin,
    /// Level 50 or more.
    Moderator,
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MembershipView {
    Joined,
    Invited,
}

/// A member of a room. `Debug` hides the display name.
#[derive(Clone, PartialEq, Eq)]
pub struct RoomMemberView {
    pub user_id: UserId,
    pub display_name: Option<String>,
    pub avatar: Option<AvatarId>,
    pub power: PowerLevelView,
    pub role: Role,
    pub membership: MembershipView,
}

impl fmt::Debug for RoomMemberView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoomMemberView")
            .field("user_id", &self.user_id)
            .field("display_name", &hide_opt(&self.display_name))
            .field("avatar", &self.avatar)
            .field("power", &self.power)
            .field("role", &self.role)
            .field("membership", &self.membership)
            .finish()
    }
}

/// The user's own profile. `Debug` hides the display name.
#[derive(Clone, PartialEq, Eq)]
pub struct OwnProfileView {
    pub display_name: Option<String>,
    pub avatar: Option<AvatarId>,
}

impl fmt::Debug for OwnProfileView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnProfileView")
            .field("display_name", &hide_opt(&self.display_name))
            .field("avatar", &self.avatar)
            .finish()
    }
}

/// A space the user has joined. `Debug` hides the name.
#[derive(Clone, PartialEq, Eq)]
pub struct SpaceView {
    pub id: RoomId,
    pub name: String,
    pub avatar: Option<AvatarId>,
    /// 0 is a top-level space.
    pub level: u32,
    pub children: u64,
    /// The SDK space filter's descendants, unchanged, at most
    /// [`MAX_SPACE_ROOMS`]. At level 0 these are the direct children, rooms and
    /// sub-spaces alike; at level 1 all descendants, with the space itself
    /// last. To get rooms only, leave out `id`.
    pub rooms: Vec<RoomId>,
}

/// Muted rooms are left out of the sums, and the sums saturate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UnreadCountsView {
    pub notifications: u64,
    pub highlights: u64,
    /// Some room is marked unread or has unread messages.
    pub unread: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceUnreadView {
    pub space: RoomId,
    /// For a top-level space: its direct rooms and the descendants of its
    /// sub-spaces, each room once. A space ID never counts as a room.
    pub counts: UnreadCountsView,
}

/// The most room IDs [`SpaceView::rooms`] carries; the rest are left out.
pub const MAX_SPACE_ROOMS: usize = 2000;

impl fmt::Debug for SpaceView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpaceView")
            .field("id", &self.id)
            .field("name", &hide(&self.name))
            .field("avatar", &self.avatar)
            .field("level", &self.level)
            .field("children", &self.children)
            .field("rooms", &self.rooms.len())
            .finish()
    }
}

/// A thread's summary, on its root message. `Debug` hides the name and preview.
#[derive(Clone, PartialEq, Eq)]
pub struct ThreadSummaryView {
    pub replies: u32,
    pub latest_sender: Option<UserId>,
    pub latest_sender_name: Option<String>,
    /// The start of the latest reply's text.
    pub latest_preview: Option<String>,
}

impl fmt::Debug for ThreadSummaryView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadSummaryView")
            .field("replies", &self.replies)
            .field("latest_sender", &self.latest_sender)
            .field("latest_sender_name", &hide_opt(&self.latest_sender_name))
            .field("latest_preview", &hide_opt(&self.latest_preview))
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

/// The name of a custom colour theme, as kept in the local settings.
///
/// Valid names are 1 to 32 bytes of `[A-Za-z0-9 _-]` with no leading or
/// trailing space, and not "twicecat" or "default" in any case (those name the
/// built-in theme), nor a Windows device name in any case (`CON`, `PRN`, `AUX`,
/// `NUL`, `COM1` to `COM9`, `LPT1` to `LPT9`), which Windows will not take as a
/// file name. Such a name is safe to show and to use in a file name.
/// `None` in [`UiSettings::theme_name`] means the built-in theme.
///
/// ```
/// use twicecat_core::api::ThemeName;
/// let name = ThemeName::try_from("Nord Dark").unwrap();
/// assert_eq!(name.as_str(), "Nord Dark");
/// assert!(ThemeName::try_from("a_b-c 1").is_ok());
/// assert!(ThemeName::try_from("../x").is_err());
/// assert!(ThemeName::try_from("").is_err());
/// assert!(ThemeName::try_from(" lead").is_err());
/// assert!(ThemeName::try_from("TwiceCat").is_err());
/// assert!(ThemeName::try_from("con").is_err());
/// assert!(ThemeName::try_from("COM1").is_err());
/// assert!(ThemeName::try_from("COM10").is_ok());
/// assert!(ThemeName::try_from("a".repeat(33).as_str()).is_err());
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeName {
    bytes: [u8; Self::MAX_LEN],
    len: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("not a valid theme name")]
pub struct ThemeNameError;

impl ThemeName {
    /// In bytes.
    pub const MAX_LEN: usize = 32;

    /// Always ASCII: the bytes were checked when the name was made.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}

impl TryFrom<&str> for ThemeName {
    type Error = ThemeNameError;

    fn try_from(name: &str) -> Result<Self, Self::Error> {
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-');
        let ok = (1..=Self::MAX_LEN).contains(&name.len())
            && name.bytes().all(plain)
            && !name.starts_with(' ')
            && !name.ends_with(' ')
            && !["twicecat", "default"]
                .iter()
                .any(|reserved| name.eq_ignore_ascii_case(reserved))
            && !is_windows_device_name(name);
        if !ok {
            return Err(ThemeNameError);
        }
        let mut bytes = [0; Self::MAX_LEN];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        let len = u8::try_from(name.len()).map_err(|_| ThemeNameError)?;
        Ok(Self { bytes, len })
    }
}

/// Whether Windows reserves the name for a device (`CON`, `COM1`, ...).
fn is_windows_device_name(name: &str) -> bool {
    const PLAIN: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    if PLAIN.iter().any(|d| name.eq_ignore_ascii_case(d)) {
        return true;
    }
    let bytes = name.as_bytes();
    bytes.len() == 4
        && (bytes[..3].eq_ignore_ascii_case(b"COM") || bytes[..3].eq_ignore_ascii_case(b"LPT"))
        && (b'1'..=b'9').contains(&bytes[3])
}

impl std::fmt::Debug for ThemeName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ThemeName({:?})", self.as_str())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DensityChoice {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoomListChoice {
    /// Names and details.
    #[default]
    Expanded,
    /// Avatars only.
    Rail,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpacesRailChoice {
    /// Icons and names.
    #[default]
    Expanded,
    /// Icons only.
    Collapsed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoomSortChoice {
    /// The SDK's order: most recent activity first.
    #[default]
    Activity,
    Name,
}

/// Whether Twicecat may check GitHub for a newer version once a day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateCheckChoice {
    #[default]
    Unasked,
    Off,
    On,
}

/// Settings kept on this device only. No secrets, no content.
///
/// The appearance fields default to "no visible change": no theme name (the
/// built-in theme), comfortable density, an expanded room list and 100 % text.
///
/// ```
/// use twicecat_core::api::{DensityChoice, RoomListChoice, SpacesRailChoice, ThemeChoice, UiSettings};
/// let s = UiSettings::default();
/// assert_eq!(s.theme, ThemeChoice::System);
/// assert!(s.desktop_notifications && s.show_message_content && s.tray_badge);
/// assert_eq!(s.theme_name, None);
/// assert_eq!(s.density, DensityChoice::Comfortable);
/// assert_eq!(s.room_list, RoomListChoice::Expanded);
/// assert_eq!(s.spaces_rail, SpacesRailChoice::Expanded);
/// assert_eq!(s.text_scale_percent, 100);
/// assert_eq!(s.room_sort, twicecat_core::api::RoomSortChoice::Activity);
/// assert!(!s.unread_first);
/// assert_eq!(s.update_check, twicecat_core::api::UpdateCheckChoice::Unasked);
/// assert_eq!(s.update_checked_at, 0);
/// assert!(s.shortcuts.is_empty());
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiSettings {
    pub theme: ThemeChoice,
    pub desktop_notifications: bool,
    pub show_message_content: bool,
    pub tray_badge: bool,
    /// `None` is the built-in theme.
    pub theme_name: Option<ThemeName>,
    pub density: DensityChoice,
    pub room_list: RoomListChoice,
    pub spaces_rail: SpacesRailChoice,
    /// 80 to 200, in steps of 10.
    pub text_scale_percent: u16,
    /// Show every setting instead of the few a person with little technical
    /// knowledge needs.
    pub advanced_settings: bool,
    pub update_check: UpdateCheckChoice,
    /// When the last check was sent, seconds since the Unix epoch (0: never).
    pub update_checked_at: u64,
    pub room_sort: RoomSortChoice,
    pub unread_first: bool,
    /// The shortcuts the user changed, as (id, chord) pairs; an empty chord is
    /// a shortcut the user cleared. The core only stores the text (see
    /// [`MAX_SAVED_SHORTCUTS`] and [`is_valid_shortcut_text`]); the app reads
    /// it.
    pub shortcuts: Vec<(String, String)>,
}

/// The most changed shortcuts `settings.json` keeps.
pub const MAX_SAVED_SHORTCUTS: usize = 64;

pub const MAX_SHORTCUT_TEXT_BYTES: usize = 64;

/// Whether `text` may be a saved shortcut id or chord: at most
/// [`MAX_SHORTCUT_TEXT_BYTES`] bytes and no control character. An empty text
/// is allowed (a cleared chord).
///
/// ```
/// use twicecat_core::api::is_valid_shortcut_text;
/// assert!(is_valid_shortcut_text("Ctrl+Shift+m"));
/// assert!(is_valid_shortcut_text(""));
/// assert!(!is_valid_shortcut_text("Ctrl+\n"));
/// assert!(!is_valid_shortcut_text(&"a".repeat(65)));
/// ```
pub fn is_valid_shortcut_text(text: &str) -> bool {
    text.len() <= MAX_SHORTCUT_TEXT_BYTES && !text.chars().any(char::is_control)
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::System,
            desktop_notifications: true,
            show_message_content: true,
            tray_badge: true,
            theme_name: None,
            density: DensityChoice::Comfortable,
            room_list: RoomListChoice::Expanded,
            spaces_rail: SpacesRailChoice::Expanded,
            text_scale_percent: 100,
            advanced_settings: false,
            update_check: UpdateCheckChoice::Unasked,
            update_checked_at: 0,
            room_sort: RoomSortChoice::Activity,
            unread_first: false,
            shortcuts: Vec::new(),
        }
    }
}

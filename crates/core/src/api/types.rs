//! Plain data types of the core API.

use std::fmt;

use thiserror::Error;
use zeroize::Zeroizing;

use super::rooms::hide;
use super::{MediaContent, RoomNotificationModeView, Shield, ThreadSummaryView, UtdReason};

/// A `String` newtype with transparent serde (the bare string) and no `Debug`.
macro_rules! bare_string_newtype {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Clone, PartialEq, Eq, Hash, PartialOrd, Ord, ::serde::Serialize, ::serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    };
}

pub(super) use bare_string_newtype;

/// One that can be printed.
macro_rules! string_newtype {
    ($(#[$meta:meta])* $name:ident) => {
        $crate::api::types::bare_string_newtype!($(#[$meta])* #[derive(Debug)] $name);

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

pub(super) use string_newtype;

string_newtype!(
    /// Such as `!abc:example.org`.
    RoomId
);
string_newtype!(
    /// Such as `@alice:example.org`.
    UserId
);
string_newtype!(DeviceId);
string_newtype!(
    /// Such as `$abc`.
    EventId
);
string_newtype!(
    /// Holds the avatar's `mxc://` URI, checked when the avatar is fetched, not
    /// when the ID is built.
    AvatarId
);

/// The bytes of an encoded avatar image. `Debug` shows only the length.
///
/// ```
/// use twicecat_core::api::AvatarImage;
/// let img = AvatarImage::from(vec![1, 2, 3]);
/// assert_eq!(format!("{img:?}"), "AvatarImage(<3 bytes>)");
/// assert_eq!(img.as_bytes(), &[1, 2, 3]);
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct AvatarImage(Vec<u8>);

impl AvatarImage {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

impl From<Vec<u8>> for AvatarImage {
    fn from(value: Vec<u8>) -> Self {
        Self(value)
    }
}

impl fmt::Debug for AvatarImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AvatarImage(<{} bytes>)", self.0.len())
    }
}

/// The last message of a room, for the room list. `Debug` hides the body.
#[derive(Clone, PartialEq, Eq)]
pub struct MessagePreview {
    pub sender: UserId,
    pub sender_name: Option<String>,
    /// First line of the message text, shortened.
    pub body: String,
    pub timestamp_ms: u64,
    pub is_own: bool,
}

// Manual impl: the body is user content and must not reach logs.
impl fmt::Debug for MessagePreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessagePreview")
            .field("sender", &self.sender)
            .field("sender_name", &self.sender_name)
            .field("body", &hide(&self.body))
            .field("timestamp_ms", &self.timestamp_ms)
            .field("is_own", &self.is_own)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RoomListTab {
    #[default]
    All,
    People,
    /// Group rooms that are not spaces.
    Rooms,
    Spaces,
    /// Rooms with unread messages, or marked unread.
    Unreads,
    /// Rooms with unread mentions, or marked unread.
    Mentions,
    Favourites,
    LowPriority,
    Invites,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct RoomListQuery {
    pub tab: RoomListTab,
    /// A name filter, insensitive to case and diacritics; blank means none.
    pub search: String,
    /// Only the rooms inside this space and its sub-spaces. An unknown space
    /// shows an empty list.
    pub space: Option<RoomId>,
}

/// Hides what the user searches for.
impl fmt::Debug for RoomListQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoomListQuery")
            .field("tab", &self.tab)
            .field("search", &hide(&self.search))
            .field("space", &self.space)
            .finish()
    }
}

/// A password. `Debug` never shows the value, and the memory is zeroized on
/// drop (each clone separately).
///
/// ```
/// use twicecat_core::api::Password;
/// let p = Password::from("hunter2");
/// assert!(!format!("{p:?}").contains("hunter2"));
/// assert_eq!(p.expose(), "hunter2");
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Password(Zeroizing<String>);

impl Password {
    /// Call only where the password is actually needed.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for Password {
    fn from(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
}

impl From<&str> for Password {
    fn from(value: &str) -> Self {
        Self(Zeroizing::new(value.to_owned()))
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(<redacted>)")
    }
}

/// Text of an outgoing message. `Debug` shows only its byte length, and the
/// memory is zeroized on drop (each clone separately).
///
/// ```
/// use twicecat_core::api::MessageText;
/// let t = MessageText::from("hello");
/// assert!(!format!("{t:?}").contains("hello"));
/// assert_eq!(t.expose(), "hello");
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct MessageText(Zeroizing<String>);

impl MessageText {
    /// Call only where the text is actually needed.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for MessageText {
    fn from(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
}

impl From<&str> for MessageText {
    fn from(value: &str) -> Self {
        Self(Zeroizing::new(value.to_owned()))
    }
}

impl fmt::Debug for MessageText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MessageText(<{} bytes>)", self.0.len())
    }
}

/// An OAuth authorization URL. It carries `state` and the PKCE challenge in
/// its query, so `Debug` shows only scheme and host.
///
/// ```
/// use twicecat_core::api::AuthUrl;
/// let u = AuthUrl::from("https://auth.example.org/a?state=s");
/// assert!(!format!("{u:?}").contains("state"));
/// assert_eq!(u.expose(), "https://auth.example.org/a?state=s");
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct AuthUrl(String);

impl AuthUrl {
    /// Call only to open the URL in a browser.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for AuthUrl {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for AuthUrl {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl fmt::Debug for AuthUrl {
    /// "scheme://host" only: no userinfo, path, query or fragment.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (scheme, rest) = self.0.split_once("://").unwrap_or(("?", ""));
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = authority.rsplit('@').next().unwrap_or("");
        write!(f, "AuthUrl({scheme}://{host}/<redacted>)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncState {
    Idle,
    Running,
    /// The server is unreachable; the SDK polls until it is back.
    Offline,
    /// A restart after a failure is pending or in progress.
    Reconnecting {
        /// Consecutive failed attempts so far.
        attempt: u32,
    },
    /// The text holds no secret.
    Error(String),
    Terminated,
}

/// Whether a room is end-to-end encrypted, as far as the core knows.
///
/// `Unknown` means the sync has not yet provided what is needed to decide; it
/// must not be shown as "not encrypted".
///
/// ```
/// use twicecat_core::api::RoomEncryption;
/// assert_eq!(RoomEncryption::default(), RoomEncryption::Unknown);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoomEncryption {
    Encrypted,
    NotEncrypted,
    #[default]
    Unknown,
}

/// `Debug` hides the preview body (see [`MessagePreview`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomSummary {
    pub id: RoomId,
    /// The display name, or the room ID if the room has none.
    pub name: String,
    pub unread_messages: u64,
    pub unread_mentions: u64,
    pub unread_notifications: u64,
    /// The room's own, or its DM partner's.
    pub avatar: Option<AvatarId>,
    pub is_dm: bool,
    pub is_space: bool,
    /// A voice room (MSC3417 `org.matrix.msc3417.call`), joined like a Discord
    /// channel.
    pub is_call_room: bool,
    /// The user is invited and has not joined.
    pub is_invite: bool,
    /// Mentions and keyword matches.
    pub highlights: u64,
    /// Manually marked as unread.
    pub marked_unread: bool,
    pub last_message: Option<MessagePreview>,
    pub is_encrypted: bool,
    /// `is_encrypted` equals `encryption == RoomEncryption::Encrypted`.
    pub encryption: RoomEncryption,
    /// The one other user of a direct message; `None` for other rooms and for
    /// DMs with no or several other users.
    pub dm_peer: Option<UserId>,
    /// `None` when the room follows the account default.
    pub notification_mode: Option<RoomNotificationModeView>,
    pub is_favourite: bool,
    pub is_low_priority: bool,
}

impl RoomSummary {
    /// A summary with zero counts, `false` flags and no avatar or preview.
    ///
    /// ```
    /// use twicecat_core::api::{RoomId, RoomSummary};
    /// let r = RoomSummary::new(RoomId::from("!r:x"), "Lounge".into());
    /// assert_eq!(r.unread_messages, 0);
    /// assert!(r.last_message.is_none());
    /// ```
    pub fn new(id: RoomId, name: String) -> Self {
        Self {
            id,
            name,
            unread_messages: 0,
            unread_mentions: 0,
            unread_notifications: 0,
            avatar: None,
            is_dm: false,
            is_space: false,
            is_call_room: false,
            is_invite: false,
            highlights: 0,
            marked_unread: false,
            last_message: None,
            is_encrypted: false,
            encryption: RoomEncryption::Unknown,
            dm_peer: None,
            notification_mode: None,
            is_favourite: false,
            is_low_priority: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendStatus {
    /// Queued or in flight.
    Sending,
    /// Accepted by the server, or received from it.
    Sent,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
    pub code: bool,
    /// Set by the sender (`data-mx-color` or `<font color>`), as red, green,
    /// blue. The app may adjust it for readability.
    pub color: Option<[u8; 3]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MentionTarget {
    User(UserId),
    /// By alias or ID.
    Room(String),
}

/// An inline element of formatted text. `Debug` hides all text.
#[derive(Clone, PartialEq, Eq)]
pub enum Inline {
    Text {
        text: String,
        style: TextStyle,
    },
    Link {
        text: String,
        /// `http`, `https` or `mailto`, normalized and checked by the core.
        url: String,
        style: TextStyle,
    },
    Mention {
        target: MentionTarget,
        label: String,
    },
    LineBreak,
    /// Hidden text, revealed on demand.
    Spoiler(Vec<Inline>),
}

impl Inline {
    fn count(&self) -> usize {
        match self {
            Self::Spoiler(inner) => 1 + inner.iter().map(Self::count).sum::<usize>(),
            _ => 1,
        }
    }
}

// Manual impl: the text is user content and must not reach logs.
impl fmt::Debug for Inline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text { text, .. } => write!(f, "Text({:?})", hide(text)),
            Self::Link { text, .. } => write!(f, "Link({:?})", hide(text)),
            Self::Mention { label, .. } => write!(f, "Mention({:?})", hide(label)),
            Self::LineBreak => f.write_str("LineBreak"),
            Self::Spoiler(inner) => write!(f, "Spoiler(<{} inlines>)", inner.len()),
        }
    }
}

/// A block of formatted text. `Debug` hides all text.
#[derive(Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    Heading {
        /// 1 to 6.
        level: u8,
        inlines: Vec<Inline>,
    },
    Quote(Vec<Block>),
    List {
        ordered: bool,
        /// First number of an ordered list, when not 1.
        start: Option<u64>,
        /// One block sequence per item.
        items: Vec<Vec<Block>>,
    },
    Code {
        text: String,
    },
    Rule,
}

impl Block {
    /// Counts of blocks and inlines, this block included.
    fn count(&self) -> (usize, usize) {
        match self {
            Self::Paragraph(i) | Self::Heading { inlines: i, .. } => {
                (1, i.iter().map(Inline::count).sum())
            }
            Self::Quote(b) => Self::sum(1, b.iter()),
            Self::List { items, .. } => Self::sum(1, items.iter().flatten()),
            Self::Code { .. } | Self::Rule => (1, 0),
        }
    }

    fn sum<'a>(own: usize, children: impl Iterator<Item = &'a Block>) -> (usize, usize) {
        children
            .map(Self::count)
            .fold((own, 0), |a, b| (a.0 + b.0, a.1 + b.1))
    }
}

// Manual impl: the text is user content and must not reach logs.
impl fmt::Debug for Block {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (blocks, inlines) = self.count();
        let name = match self {
            Self::Paragraph(_) => "Paragraph",
            Self::Heading { .. } => "Heading",
            Self::Quote(_) => "Quote",
            Self::List { .. } => "List",
            Self::Code { .. } => "Code",
            Self::Rule => "Rule",
        };
        write!(f, "{name}(<{blocks} blocks, {inlines} inlines>)")
    }
}

/// Formatted message text, free of HTML. `Debug` shows only counts.
///
/// ```
/// use twicecat_core::api::RichText;
/// assert!(RichText::default().blocks.is_empty());
/// assert_eq!(format!("{:?}", RichText::default()), "RichText(<0 blocks, 0 inlines>)");
/// ```
#[derive(Clone, Default, PartialEq, Eq)]
pub struct RichText {
    pub blocks: Vec<Block>,
}

impl fmt::Debug for RichText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (blocks, inlines) = self
            .blocks
            .iter()
            .map(Block::count)
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        write!(f, "RichText(<{blocks} blocks, {inlines} inlines>)")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageKind {
    #[default]
    Text,
    /// Such as a bot answer.
    Notice,
    /// `/me`.
    Emote,
}

/// The unsent text of a room's composer, kept in the session store between
/// visits and restarts. `Debug` shows sizes only.
#[derive(Clone, PartialEq, Eq)]
pub struct Draft {
    /// As typed (markdown source).
    pub text: MessageText,
    /// Mentions picked from the suggestions whose labels are in `text`.
    pub mentions: Vec<MentionRef>,
    pub reply_to: Option<EventId>,
}

// Manual impl: the text and labels are user content.
impl fmt::Debug for Draft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Draft")
            .field("text", &self.text)
            .field("mentions", &self.mentions.len())
            .field("reply_to", &self.reply_to.is_some())
            .finish()
    }
}

/// How the text of an [`OutgoingMessage`] becomes an event, as Element's
/// `/plain`, `/html`, `/spoiler` and `/rainbow` do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextFormat {
    #[default]
    Markdown,
    /// No formatted body.
    Plain,
    /// Sent as the body and, sanitised, as the formatted body.
    Html,
    /// Sent as the body, and inside a `data-mx-spoiler` span (sanitised) as the
    /// formatted body.
    Spoiler,
    /// Sent as the body, and with each character in a `data-mx-color` span as
    /// the formatted body.
    Rainbow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyState {
    Ready,
    Loading,
    /// The quoted event is missing or unreadable.
    Unavailable,
}

/// The message a reply answers. `Debug` hides the body.
#[derive(Clone, PartialEq, Eq)]
pub struct ReplyPreview {
    pub event_id: EventId,
    pub sender: UserId,
    pub sender_name: Option<String>,
    /// One line, at most 200 characters.
    pub body: String,
    pub state: ReplyState,
}

// Manual impl: the body is user content and must not reach logs.
impl fmt::Debug for ReplyPreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReplyPreview")
            .field("event_id", &self.event_id)
            .field("sender", &self.sender)
            .field("sender_name", &self.sender_name)
            .field("body", &hide(&self.body))
            .field("state", &self.state)
            .finish()
    }
}

/// The reactions with one key on a message. `Debug` hides the key.
#[derive(Clone, PartialEq, Eq)]
pub struct ReactionGroup {
    /// Usually an emoji.
    pub key: String,
    /// How many users reacted with it.
    pub count: u32,
    /// The logged-in user is one of them.
    pub own: bool,
    /// At most 5 of the reacting users.
    pub senders: Vec<UserId>,
}

// Manual impl: the key is user content and must not reach logs.
impl fmt::Debug for ReactionGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReactionGroup")
            .field("key", &hide(&self.key))
            .field("count", &self.count)
            .field("own", &self.own)
            .field("senders", &self.senders)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemActions {
    pub can_reply: bool,
    pub can_edit: bool,
    pub can_redact: bool,
    pub can_react: bool,
    pub can_copy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendFailure {
    /// Retrying may help, for example after a network failure.
    pub recoverable: bool,
}

/// Beyond the message's plain text. `Debug` hides the content, the quoted body
/// and the reaction keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageDetails {
    pub sender_name: Option<String>,
    /// Another room member has the same display name.
    pub sender_name_ambiguous: bool,
    pub kind: MessageKind,
    /// Always filled: the plain body when there is no usable formatted one.
    pub content: RichText,
    pub edited: bool,
    /// The message mentions the logged-in user.
    pub highlighted: bool,
    pub reply_to: Option<ReplyPreview>,
    pub reactions: Vec<ReactionGroup>,
    pub actions: ItemActions,
    pub send_failure: Option<SendFailure>,
    /// `None` when there is nothing to show.
    pub shield: Option<Shield>,
    /// The message `body` is then the caption, or the file name when there is
    /// none.
    pub media: Option<Box<MediaContent>>,
    /// The thread this message starts.
    pub thread: Option<ThreadSummaryView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateChange {
    Joined,
    Left,
    Invited {
        target: UserId,
        target_name: Option<String>,
    },
    Kicked {
        target: UserId,
        target_name: Option<String>,
    },
    Banned {
        target: UserId,
        target_name: Option<String>,
    },
    Unbanned {
        target: UserId,
        target_name: Option<String>,
    },
    InviteAccepted,
    InviteRejected,
    InviteRevoked {
        target: UserId,
        target_name: Option<String>,
    },
    Knocked,
    KnockAccepted {
        target: UserId,
        target_name: Option<String>,
    },
    KnockRetracted,
    KnockDenied {
        target: UserId,
        target_name: Option<String>,
    },
    DisplayName {
        old: Option<String>,
        new: Option<String>,
    },
    Avatar,
    RoomCreated,
    RoomName {
        /// `None` when removed.
        name: Option<String>,
    },
    Topic,
    RoomAvatar,
    Encryption,
    /// MatrixRTC's `m.rtc.notification`.
    CallStarted,
    /// An old-style one-to-one call (`m.call.invite`), which Twicecat cannot
    /// join.
    LegacyCall,
    Other {
        event_type: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceholderKind {
    Redacted,
    UnableToDecrypt,
    Sticker,
    Poll,
    Location,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaginationState {
    Idle,
    Loading,
    ReachedStart,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypingUser {
    pub user_id: UserId,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub user_id: UserId,
    pub display_name: Option<String>,
}

/// The label as typed and its user. `Debug` hides the label.
#[derive(Clone, PartialEq, Eq)]
pub struct MentionRef {
    /// The text that stands for the user in the message source.
    pub label: String,
    pub user_id: UserId,
}

// Manual impl: the label is user content and must not reach logs.
impl fmt::Debug for MentionRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MentionRef")
            .field("label", &hide(&self.label))
            .field("user_id", &self.user_id)
            .finish()
    }
}

/// `Debug` shows lengths only.
#[derive(Clone, PartialEq, Eq)]
pub struct OutgoingMessage {
    pub room_id: RoomId,
    /// Markdown unless `format` says otherwise.
    pub text: MessageText,
    /// Mentions whose labels appear in `text`.
    pub mentions: Vec<MentionRef>,
    /// `TimelineItem::id` of the message to reply to.
    pub reply_to: Option<String>,
    pub kind: MessageKind,
    pub format: TextFormat,
    /// Send into the thread rooted at this event.
    pub thread_root: Option<EventId>,
}

// Manual impl: the text and labels are user content.
impl fmt::Debug for OutgoingMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutgoingMessage")
            .field("room_id", &self.room_id)
            .field("text", &self.text)
            .field("mentions", &self.mentions.len())
            .field("reply_to", &self.reply_to.is_some())
            .field("kind", &self.kind)
            .field("format", &self.format)
            .field("thread_root", &self.thread_root)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Send,
    Edit,
    Redact,
    React,
    Retry,
    Discard,
    Paginate,
    Receipt,
    Typing,
    Members,
    Recovery,
    CrossSigning,
    Verification,
    /// Listing or renaming devices, or watching a user's trust.
    Devices,
    /// Every failure of signing devices out, so a caller can tell it from the
    /// other device actions.
    SignOutDevices,
    Media,
    Upload,
    Notifications,
    Rooms,
    Profile,
    Thread,
    RoomTag,
}

/// A room has at most one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomTagView {
    Favourite,
    LowPriority,
}

#[derive(Clone, PartialEq, Eq)]
pub enum TimelineItemKind {
    Message {
        sender: UserId,
        body: String,
        is_own: bool,
        /// Milliseconds since the Unix epoch, as are the other `timestamp_ms`.
        timestamp_ms: u64,
        sent: SendStatus,
        details: Box<MessageDetails>,
    },
    DateDivider {
        /// Any instant of the day.
        timestamp_ms: u64,
    },
    /// The point up to which the user has read.
    ReadMarker,
    TimelineStart,
    State {
        sender: UserId,
        sender_name: Option<String>,
        timestamp_ms: u64,
        change: StateChange,
    },
    /// An event with no content to show: redacted, undecryptable or
    /// unsupported.
    Placeholder {
        sender: UserId,
        sender_name: Option<String>,
        is_own: bool,
        timestamp_ms: u64,
        what: PlaceholderKind,
        /// Only for [`PlaceholderKind::UnableToDecrypt`].
        utd: Option<UtdReason>,
    },
    Other,
}

// Manual impl: the body is user content and must not reach logs.
impl fmt::Debug for TimelineItemKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Message {
                sender,
                is_own,
                timestamp_ms,
                sent,
                body,
                details,
            } => f
                .debug_struct("Message")
                .field("sender", sender)
                .field("body", &hide(body))
                .field("is_own", is_own)
                .field("timestamp_ms", timestamp_ms)
                .field("sent", sent)
                .field("details", details)
                .finish(),
            Self::DateDivider { timestamp_ms } => f
                .debug_struct("DateDivider")
                .field("timestamp_ms", timestamp_ms)
                .finish(),
            Self::ReadMarker => f.write_str("ReadMarker"),
            Self::TimelineStart => f.write_str("TimelineStart"),
            Self::State {
                sender,
                sender_name,
                timestamp_ms,
                change,
            } => f
                .debug_struct("State")
                .field("sender", sender)
                .field("sender_name", sender_name)
                .field("timestamp_ms", timestamp_ms)
                .field("change", change)
                .finish(),
            Self::Placeholder {
                sender,
                sender_name,
                is_own,
                timestamp_ms,
                what,
                utd,
            } => f
                .debug_struct("Placeholder")
                .field("sender", sender)
                .field("sender_name", sender_name)
                .field("is_own", is_own)
                .field("timestamp_ms", timestamp_ms)
                .field("what", what)
                .field("utd", utd)
                .finish(),
            Self::Other => f.write_str("Other"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimelineItem {
    /// Stable and unique within its timeline.
    pub id: String,
    /// `None` for dividers, markers and local echoes not sent yet.
    pub event_id: Option<EventId>,
    pub kind: TimelineItemKind,
    /// Other users whose read receipt points at this item, at most 20.
    pub read_by: Vec<UserId>,
}

impl TimelineItem {
    /// An item that no one has read yet.
    ///
    /// ```
    /// use twicecat_core::api::{TimelineItem, TimelineItemKind};
    /// let item = TimelineItem::new("i".into(), TimelineItemKind::ReadMarker);
    /// assert!(item.read_by.is_empty());
    /// ```
    pub fn new(id: String, kind: TimelineItemKind) -> Self {
        Self {
            id,
            event_id: None,
            kind,
            read_by: Vec::new(),
        }
    }
}

/// Messages never contain secrets.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CoreError {
    #[error("login failed: {0}")]
    Login(String),
    /// The homeserver could not be reached or discovered.
    #[error("network error: {0}")]
    Network(String),
    /// The local store or the secret store failed.
    #[error("storage error: {0}")]
    Storage(String),
    #[error("the server does not support OAuth login")]
    OAuthNotSupported,
    #[error("cancelled")]
    Cancelled,
    #[error("not logged in")]
    NotLoggedIn,
    #[error("unknown room {0}")]
    UnknownRoom(RoomId),
    /// A command for the selected room came before `SelectRoom`.
    #[error("no room selected")]
    NoRoomSelected,
    /// The item named by an action is not in the timeline (any more).
    #[error("timeline item not found")]
    ItemNotFound,
    #[error("action not allowed")]
    NotAllowed,
    /// A call could not be joined or kept up.
    #[error("call error: {0}")]
    Call(String),
    #[error("audio error: {0}")]
    Audio(String),
    #[error("not in a call")]
    NotInCall,
    #[error("internal error: {0}")]
    Internal(String),
    /// The password was rejected.
    #[error("re-authentication failed")]
    ReauthFailed,
    /// Another operation of the same kind is already running.
    #[error("busy")]
    Busy,
    /// Says what, in a few words.
    #[error("not supported yet: {0}")]
    NotSupported(String),
}

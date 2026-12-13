//! Desktop notifications (plan Q10, Q11).
//!
//! The core sends every notification the push rules produce, always with a
//! short preview. This module decides whether to show one, folds bursts into
//! one notification per room, builds the text that reaches the operating
//! system, and hands it to a [`Notifier`]. The decisions are pure functions so
//! tests need no desktop.
//!
//! Everything that reaches the OS is sanitised: names and previews go through
//! [`crate::text_safety`], user IDs are cleaned the same way, and the body is
//! escaped for the markup a notification server may interpret. With "Show
//! message content" off the preview is dropped before a [`Toast`] is built, so
//! it never leaves the app.

use std::collections::{HashMap, VecDeque};
use std::convert::identity;
use std::fmt;
use std::time::{Duration, Instant};

use iced::Task;
use iced::futures::stream;
use tokio::sync::mpsc;
use twicecat_core::api::{
    NotificationKind, NotificationView, RoomId, RoomNotificationModeView, UiSettings,
};

use crate::state::Message;
use crate::text_safety::one_line_capped;

/// Notifications for one room within this long of the first one are folded
/// into that notification (plan Q10).
pub const FOLD_WINDOW: Duration = Duration::from_secs(3);

/// How many rooms the folding state remembers.
pub const MAX_FOLDED_ROOMS: usize = 64;

/// Longest title (room or sender name), in characters.
pub const MAX_TITLE_CHARS: usize = 80;

/// Longest sender name inside a body, in characters.
pub const MAX_SENDER_CHARS: usize = 48;

/// Longest preview, in characters. The core already caps it at 120.
pub const MAX_PREVIEW_CHARS: usize = 120;

/// Body without message content.
pub const BODY_NEW_MESSAGE: &str = "New message";
/// Body of a mention without message content.
pub const BODY_MENTIONED: &str = "Mentioned you";
/// Body of an invitation without message content.
pub const BODY_INVITED: &str = "Invited you";
/// Body of a ringing call without message content.
pub const BODY_CALLING: &str = "Incoming call";
/// Body of a group call's quiet notification without message content.
pub const BODY_CALL_STARTED: &str = "A call started";

/// Whether a notification may be shown now: desktop notifications are on and
/// the window is **not** focused. A focused window never shows one, which
/// covers the selected room too; an unfocused window shows the selected
/// room's as well, since nobody is looking at it.
pub fn should_show(window_focused: bool, settings: &UiSettings) -> bool {
    settings.desktop_notifications && !window_focused
}

/// How the next notification of a room is delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// A new notification.
    New,
    /// Update the room's notification: `count` messages so far. `replace` is
    /// the OS ID of the shown notification, when it is known yet.
    Fold {
        /// Messages in the window, this one included (at least 2).
        count: u32,
        /// The notification to replace.
        replace: Option<u32>,
    },
}

#[derive(Debug)]
struct Fold {
    started: Instant,
    count: u32,
    shown: Option<u32>,
}

/// Per-room folding of bursts (plan Q10): at most one new notification per
/// room every [`FOLD_WINDOW`].
#[derive(Debug, Default)]
pub struct Folding {
    rooms: HashMap<RoomId, Fold>,
}

impl Folding {
    /// Records a notification for `room` at `now` and says how to deliver it.
    pub fn admit(&mut self, room: &RoomId, now: Instant) -> Delivery {
        if let Some(fold) = self.rooms.get_mut(room)
            && now.saturating_duration_since(fold.started) < FOLD_WINDOW
        {
            fold.count = fold.count.saturating_add(1);
            return Delivery::Fold {
                count: fold.count,
                replace: fold.shown,
            };
        }
        if self.rooms.len() >= MAX_FOLDED_ROOMS && !self.rooms.contains_key(room) {
            self.rooms
                .retain(|_, fold| now.saturating_duration_since(fold.started) < FOLD_WINDOW);
            if self.rooms.len() >= MAX_FOLDED_ROOMS {
                self.rooms.clear();
            }
        }
        self.rooms.insert(
            room.clone(),
            Fold {
                started: now,
                count: 1,
                shown: None,
            },
        );
        Delivery::New
    }

    /// The OS gave the room's current notification this ID.
    pub fn shown(&mut self, room: &RoomId, id: u32) {
        if let Some(fold) = self.rooms.get_mut(room) {
            fold.shown = Some(id);
        }
    }

    /// Forgets the room's fold, so its next notification is a new one. Used
    /// when the room is read: the shown notification is gone.
    pub fn forget(&mut self, room: &RoomId) {
        self.rooms.remove(room);
    }

    /// Forgets everything (a new session).
    pub fn clear(&mut self) {
        self.rooms.clear();
    }
}

/// How many OS notification IDs [`Shown`] keeps per room.
pub const MAX_IDS_PER_ROOM: usize = 4;

/// The OS IDs of the notifications shown for each room, so that reading a
/// room can close them. Bounded like [`Folding`]: past [`MAX_FOLDED_ROOMS`]
/// rooms the oldest room is forgotten, and its notifications are simply not
/// closed.
#[derive(Debug, Default)]
pub struct Shown {
    rooms: HashMap<RoomId, Vec<u32>>,
    /// Rooms in the order they first appeared, oldest first.
    order: VecDeque<RoomId>,
}

impl Shown {
    /// The OS gave a notification of `room` this ID.
    pub fn record(&mut self, room: &RoomId, id: u32) {
        if let Some(ids) = self.rooms.get_mut(room) {
            if !ids.contains(&id) {
                if ids.len() >= MAX_IDS_PER_ROOM {
                    ids.remove(0);
                }
                ids.push(id);
            }
            return;
        }
        while self.rooms.len() >= MAX_FOLDED_ROOMS {
            let Some(oldest) = self.order.pop_front() else {
                self.rooms.clear();
                break;
            };
            self.rooms.remove(&oldest);
        }
        self.rooms.insert(room.clone(), vec![id]);
        self.order.push_back(room.clone());
    }

    /// The IDs shown for `room`, forgotten as they are returned.
    pub fn take(&mut self, room: &RoomId) -> Vec<u32> {
        self.order.retain(|r| r != room);
        self.rooms.remove(room).unwrap_or_default()
    }

    /// Every ID of every room, forgotten as they are returned.
    pub fn take_all(&mut self) -> Vec<u32> {
        self.order.clear();
        self.rooms.drain().flat_map(|(_, ids)| ids).collect()
    }

    /// The rooms that have tracked notifications.
    pub fn rooms(&self) -> impl Iterator<Item = &RoomId> {
        self.rooms.keys()
    }

    /// Forgets everything without returning it (a new session).
    pub fn clear(&mut self) {
        self.rooms.clear();
        self.order.clear();
    }
}

/// Close requests for the notifications whose threads are waiting for a click
/// (Linux). Each waiting thread registers the OS ID of its notification and
/// selects between the click and the request.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
#[derive(Debug, Default)]
pub struct Closers {
    next_generation: u64,
    entries: HashMap<u32, (u64, iced::futures::channel::oneshot::Sender<()>)>,
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
impl Closers {
    /// Registers a waiter for notification `id`. A second registration for
    /// the same ID (a fold replaces a notification and reuses its ID) replaces
    /// the first, whose receiver then resolves as cancelled. Returns the
    /// registration's generation for [`Closers::finish`].
    pub fn register(&mut self, id: u32) -> (u64, iced::futures::channel::oneshot::Receiver<()>) {
        let (tx, rx) = iced::futures::channel::oneshot::channel();
        self.next_generation += 1;
        let generation = self.next_generation;
        self.entries.insert(id, (generation, tx));
        (generation, rx)
    }

    /// Asks the waiters of these notifications to close them.
    pub fn close(&mut self, ids: &[u32]) {
        for id in ids {
            if let Some((_, tx)) = self.entries.remove(id) {
                let _ = tx.send(());
            }
        }
    }

    /// The waiter of registration `generation` is done: removes its entry,
    /// unless a later registration took the ID over.
    pub fn finish(&mut self, id: u32, generation: u64) {
        if self.entries.get(&id).is_some_and(|(g, _)| *g == generation) {
            self.entries.remove(&id);
        }
    }
}

/// The text of one notification. `Debug` hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct Toast {
    /// One plain line.
    pub title: String,
    /// One line, escaped for notification markup.
    pub body: String,
}

impl fmt::Debug for Toast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Toast(<redacted>)")
    }
}

/// Escapes `&`, `<` and `>`: a notification server may read the body as
/// markup (links, images), and the text is someone else's.
pub fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// `text` as one capped line, or `None` when nothing visible is left.
fn visible_line(text: &str, max_chars: usize) -> Option<String> {
    let clean = one_line_capped(text, max_chars);
    let blank = clean
        .chars()
        .all(|c| c.is_whitespace() || c == char::REPLACEMENT_CHARACTER);
    (!blank).then_some(clean)
}

/// The sender as shown: the display name, else the user ID, sanitised.
fn sender_label(view: &NotificationView, max_chars: usize) -> String {
    view.sender_name
        .as_deref()
        .and_then(|name| visible_line(name, max_chars))
        .or_else(|| visible_line(view.sender.as_str(), max_chars))
        .unwrap_or_else(|| "Someone".to_owned())
}

/// Builds the notification text. `show_content` is the "Show message content"
/// setting: when off, neither the preview nor the sender is used in the body.
/// `folded` is the number of messages when the notification stands for a
/// burst (2 or more).
///
/// The title is the room's name; a direct message uses the sender's name.
pub fn build_toast(view: &NotificationView, show_content: bool, folded: Option<u32>) -> Toast {
    let title = if view.is_dm && show_content {
        sender_label(view, MAX_TITLE_CHARS)
    } else {
        visible_line(&view.room_name, MAX_TITLE_CHARS)
            .unwrap_or_else(|| crate::text_safety::NAME_PLACEHOLDER.to_owned())
    };
    let body = match folded {
        Some(count) if count >= 2 => format!("{count} new messages"),
        _ if !show_content => generic_body(view.kind).to_owned(),
        _ => content_body(view),
    };
    Toast {
        title,
        body: escape_markup(&body),
    }
}

/// The notification of an incoming call (`IncomingCall`): the room's name
/// as the title; the caller in the body only with "Show message content" on,
/// as for messages.
pub fn call_toast(
    room_name: Option<&str>,
    caller: &twicecat_core::api::UserId,
    ring: bool,
    show_content: bool,
) -> Toast {
    let title = room_name
        .and_then(|name| visible_line(name, MAX_TITLE_CHARS))
        .unwrap_or_else(|| crate::text_safety::NAME_PLACEHOLDER.to_owned());
    let body = match (show_content, ring) {
        (false, true) => BODY_CALLING.to_owned(),
        (false, false) => BODY_CALL_STARTED.to_owned(),
        (true, ring) => {
            let caller = visible_line(caller.as_str(), MAX_SENDER_CHARS)
                .unwrap_or_else(|| "Someone".to_owned());
            if ring {
                format!("{caller} is calling you")
            } else {
                format!("{caller} started a call")
            }
        }
    };
    Toast {
        title,
        body: escape_markup(&body),
    }
}

fn generic_body(kind: NotificationKind) -> &'static str {
    match kind {
        NotificationKind::Mention => BODY_MENTIONED,
        NotificationKind::Invite => BODY_INVITED,
        NotificationKind::Message | NotificationKind::Encrypted => BODY_NEW_MESSAGE,
    }
}

fn content_body(view: &NotificationView) -> String {
    let sender = sender_label(view, MAX_SENDER_CHARS);
    match view.kind {
        NotificationKind::Invite => format!("{sender} invited you"),
        _ => {
            let preview = view
                .preview
                .as_ref()
                .and_then(|p| visible_line(p.expose(), MAX_PREVIEW_CHARS));
            match (preview, view.is_dm) {
                (Some(preview), true) => preview,
                (Some(preview), false) => format!("{sender}: {preview}"),
                (None, _) => generic_body(view.kind).to_owned(),
            }
        }
    }
}

/// What to hand to the operating system.
#[derive(Clone, Debug)]
pub struct Request {
    /// The room a click opens.
    pub room_id: RoomId,
    /// The text.
    pub toast: Toast,
    /// The shown notification to update instead of adding one.
    pub replace: Option<u32>,
}

/// Shows desktop notifications. The real one talks to the desktop's
/// notification service from a worker thread; tests use a fake.
pub trait Notifier: Send {
    /// A task that shows the notification. It yields
    /// [`Message::NotificationShown`] with the OS ID, and (on Linux) a
    /// [`Message::OpenRoomFromNotification`] when the user clicks it.
    fn show(&self, request: Request) -> Task<Message>;

    /// Closes the notifications with these OS IDs, as far as the platform
    /// allows. It does not block.
    ///
    /// Known limits, on every platform: a notification of a room that is not
    /// in the app's room list when it is read (hidden by the search, tab or
    /// space filter, or not loaded yet) is not closed; a
    /// [`Message::NotificationShown`] that arrives just after this device's
    /// read receipt is not closed; an ID evicted from the tracker
    /// ([`MAX_FOLDED_ROOMS`] rooms, [`MAX_IDS_PER_ROOM`] IDs per room) is not
    /// closed. On Linux a notification shown while 16 others are already
    /// waiting cannot be closed either; on macOS nothing is closed.
    fn dismiss(&self, ids: &[u32]);
}

/// A notifier that shows nothing: the default until the real one is
/// installed.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoNotifier;

impl Notifier for NoNotifier {
    fn show(&self, _request: Request) -> Task<Message> {
        Task::none()
    }

    fn dismiss(&self, _ids: &[u32]) {}
}

/// The desktop's notification service through `notify-rust`.
///
/// Linux and Windows close notifications; Windows shows them through WinRT
/// with a tag and a group, macOS through notify-rust and shows only (see
/// [`Notifier::dismiss`] for the limits).
#[derive(Debug, Clone, Default)]
pub struct SystemNotifier {
    #[cfg(all(unix, not(target_os = "macos")))]
    closers: std::sync::Arc<std::sync::Mutex<Closers>>,
}

/// Most notifications whose click is awaited at once; each waits on its own
/// thread until the notification is closed.
#[cfg(all(unix, not(target_os = "macos")))]
const MAX_WAITING: usize = 16;

#[cfg(all(unix, not(target_os = "macos")))]
static WAITING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Notifier for SystemNotifier {
    fn show(&self, request: Request) -> Task<Message> {
        let (tx, rx) = mpsc::unbounded_channel();
        #[cfg(all(unix, not(target_os = "macos")))]
        let closers = self.closers.clone();
        // If the thread cannot start, `tx` is dropped with the closure and
        // the stream below ends at once.
        let _ = std::thread::Builder::new()
            .name("notification".into())
            .spawn(move || {
                #[cfg(all(unix, not(target_os = "macos")))]
                deliver(request, &tx, &closers);
                #[cfg(not(all(unix, not(target_os = "macos"))))]
                deliver(request, &tx);
            });
        Task::run(
            stream::unfold(rx, |mut rx| async move {
                let message = rx.recv().await?;
                Some((message, rx))
            }),
            identity,
        )
    }

    fn dismiss(&self, ids: &[u32]) {
        #[cfg(all(unix, not(target_os = "macos")))]
        self.closers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .close(ids);
        #[cfg(windows)]
        if !ids.is_empty() {
            let ids = ids.to_vec();
            // WinRT is never waited on from the UI thread. If the thread
            // cannot start, nothing is dismissed.
            let _ = std::thread::Builder::new()
                .name("notification".into())
                .spawn(move || remove_toasts(&ids));
        }
        #[cfg(target_os = "macos")]
        let _ = ids;
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn deliver(
    request: Request,
    tx: &mpsc::UnboundedSender<Message>,
    closers: &std::sync::Mutex<Closers>,
) {
    use std::pin::pin;
    use std::sync::atomic::Ordering;

    use iced::futures::executor::block_on;
    use iced::futures::future::{Either, select};
    use notify_rust::NotificationResponse;

    let Request {
        room_id,
        toast,
        replace,
    } = request;
    let mut notification = notify_rust::Notification::new();
    notification
        .appname("Twicecat")
        .summary(&toast.title)
        .body(&toast.body)
        .action("default", "Open");
    if let Some(id) = replace {
        notification.id(id);
    }
    // No service, or a refusal: nothing to tell the user about.
    let Ok(handle) = notification.show() else {
        return;
    };
    let id = handle.id();
    if WAITING.fetch_add(1, Ordering::AcqRel) >= MAX_WAITING {
        WAITING.fetch_sub(1, Ordering::AcqRel);
        // Nobody waits on it, so it cannot be closed (a known limit).
        let _ = tx.send(Message::NotificationShown { room_id, id });
        return;
    }
    // Registered before the app learns the ID, so that a close request for
    // it always finds the waiter.
    let (generation, close_rx) = closers
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .register(id);
    let _ = tx.send(Message::NotificationShown {
        room_id: room_id.clone(),
        id,
    });
    block_on(async {
        let wait = pin!(handle.wait_for_action_async(|response| {
            if matches!(response, NotificationResponse::Default)
                || matches!(response, NotificationResponse::Action(key) if key == "default")
            {
                let _ = tx.send(Message::OpenRoomFromNotification(room_id));
            }
        }));
        // Only a close request closes it; a click or a sender dropped by a
        // newer registration just ends the wait. `_wait` binds the wait
        // future so that it stays alive, unpolled, until after `close_async`.
        if let Either::Right((Ok(()), _wait)) = select(wait, close_rx).await {
            handle.close_async().await;
        }
    });
    closers
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .finish(id, generation);
    WAITING.fetch_sub(1, Ordering::AcqRel);
}

/// macOS: show only; a click raises the OS default behaviour (plan Q10, not
/// tested). Notifications are not closed by the app.
#[cfg(target_os = "macos")]
fn deliver(request: Request, _tx: &mpsc::UnboundedSender<Message>) {
    let mut notification = notify_rust::Notification::new();
    notification
        .appname("Twicecat")
        .summary(&request.toast.title)
        .body(&request.toast.body);
    let _ = notification.show();
}

/// The group every Windows toast of the app belongs to. A toast is addressed
/// by tag (its numeric ID) and group; both are limited to 64 characters, so
/// the group is a constant and never a room ID.
#[cfg(windows)]
const GROUP: &str = "twicecat";

/// The application user model ID the toasts come from: the one notify-rust
/// uses when no `app_id` is set, i.e. `Toast::POWERSHELL_APP_ID`
/// (tauri-winrt-notification 0.8.1 `src/lib.rs:328-329`, notify-rust 4.19.0
/// `src/windows.rs:76-79`). A real one needs a Start-menu shortcut from the
/// installer (a known limit).
#[cfg(windows)]
const WINDOWS_APP_ID: &str =
    "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe";

/// `text` without the characters XML 1.0 does not allow, so that `LoadXml`
/// cannot fail on message text.
#[cfg(any(windows, test))]
fn xml_safe(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !matches!(
                u32::from(*c),
                0x0..=0x8 | 0xB | 0xC | 0xE..=0x1F | 0xFFFE | 0xFFFF
            )
        })
        .collect()
}

/// The toast document: title, an empty subtitle and the body, short, silent.
/// `title` is plain text and is escaped here; `body` is already
/// [`escape_markup`] output (valid XML character data), so the XML parser
/// decodes it and `&` shows as `&`. Message text never reaches an attribute.
#[cfg(any(windows, test))]
fn toast_xml(title: &str, body: &str) -> String {
    format!(
        "<toast duration=\"short\"><visual><binding template=\"ToastGeneric\">\
<text id=\"1\">{}</text><text id=\"2\"></text><text id=\"3\">{}</text>\
</binding></visual><audio silent=\"true\"/></toast>",
        escape_markup(&xml_safe(title)),
        xml_safe(body),
    )
}

/// The next toast ID from `counter`; never 0.
#[cfg(any(windows, test))]
fn next_toast_id(counter: &std::sync::atomic::AtomicU32) -> u32 {
    loop {
        let id = counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if id != 0 {
            return id;
        }
    }
}

/// Windows: the toast is shown through WinRT with the ID as its tag, so that
/// a fold replaces it and [`SystemNotifier::dismiss`] can remove it. A click
/// does what the OS does by default (it does not open the room).
#[cfg(windows)]
fn deliver(request: Request, tx: &mpsc::UnboundedSender<Message>) {
    use std::sync::atomic::AtomicU32;

    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::HSTRING;

    static NEXT_ID: AtomicU32 = AtomicU32::new(1);

    let Request {
        room_id,
        toast,
        replace,
    } = request;
    let id = replace.unwrap_or_else(|| next_toast_id(&NEXT_ID));
    let show = || -> windows::core::Result<()> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(toast_xml(&toast.title, &toast.body)))?;
        let notification = ToastNotification::CreateToastNotification(&doc)?;
        notification.SetTag(&HSTRING::from(id.to_string()))?;
        notification.SetGroup(&HSTRING::from(GROUP))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(WINDOWS_APP_ID))?
            .Show(&notification)
    };
    // No service, or a refusal: nothing to tell the user about.
    if show().is_ok() {
        let _ = tx.send(Message::NotificationShown { room_id, id });
    }
}

/// Windows: removes the toasts with these IDs from the screen and the action
/// centre. Errors are ignored.
#[cfg(windows)]
fn remove_toasts(ids: &[u32]) {
    use windows::UI::Notifications::ToastNotificationManager;
    use windows::core::HSTRING;

    let Ok(history) = ToastNotificationManager::History() else {
        return;
    };
    let group = HSTRING::from(GROUP);
    let app = HSTRING::from(WINDOWS_APP_ID);
    for id in ids {
        let _ = history.RemoveGroupedTagWithId(&HSTRING::from(id.to_string()), &group, &app);
    }
}

/// The choices of the room header's notification menu (plan Q11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeChoice {
    /// The account's default for this kind of room.
    Default,
    /// Every message notifies.
    AllMessages,
    /// Only mentions and keywords notify.
    MentionsAndKeywords,
    /// Nothing notifies.
    Mute,
}

impl ModeChoice {
    /// All choices, in menu order.
    pub const ALL: [Self; 4] = [
        Self::AllMessages,
        Self::MentionsAndKeywords,
        Self::Mute,
        Self::Default,
    ];

    /// The choice that stands for a room's mode (`None` is the default).
    pub fn from_mode(mode: Option<RoomNotificationModeView>) -> Self {
        match mode {
            None => Self::Default,
            Some(RoomNotificationModeView::AllMessages) => Self::AllMessages,
            Some(RoomNotificationModeView::MentionsAndKeywords) => Self::MentionsAndKeywords,
            Some(RoomNotificationModeView::Mute) => Self::Mute,
        }
    }

    /// The mode to send; `None` goes back to the default.
    pub fn mode(self) -> Option<RoomNotificationModeView> {
        match self {
            Self::Default => None,
            Self::AllMessages => Some(RoomNotificationModeView::AllMessages),
            Self::MentionsAndKeywords => Some(RoomNotificationModeView::MentionsAndKeywords),
            Self::Mute => Some(RoomNotificationModeView::Mute),
        }
    }
}

impl fmt::Display for ModeChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Default => "Use default",
            Self::AllMessages => "All messages",
            Self::MentionsAndKeywords => "Mentions and keywords",
            Self::Mute => "Mute",
        })
    }
}

/// A [`ModeChoice`] as the room header's menu shows it: with the words
/// "Notifications: " in front, so the closed menu says what it sets. It
/// still stands for the same choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeaderMode(pub ModeChoice);

impl HeaderMode {
    /// All choices, in menu order.
    pub const ALL: [Self; 4] = [
        Self(ModeChoice::ALL[0]),
        Self(ModeChoice::ALL[1]),
        Self(ModeChoice::ALL[2]),
        Self(ModeChoice::ALL[3]),
    ];
}

impl fmt::Display for HeaderMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Notifications: {}", self.0)
    }
}

/// The mark a muted room shows in the list.
pub fn muted_mark(mode: Option<RoomNotificationModeView>) -> Option<&'static str> {
    (mode == Some(RoomNotificationModeView::Mute)).then_some("Muted")
}

#[cfg(test)]
pub use fake::RecordingNotifier;

#[cfg(test)]
mod fake {
    use std::sync::{Arc, Mutex};

    use iced::Task;

    use super::{Notifier, Request};
    use crate::state::Message;

    /// A fake that records what would reach the desktop.
    #[derive(Debug, Clone, Default)]
    pub struct RecordingNotifier {
        /// Every request, in order.
        pub shown: Arc<Mutex<Vec<Request>>>,
        /// Every ID asked to close, in order.
        pub dismissed: Arc<Mutex<Vec<u32>>>,
    }

    impl Notifier for RecordingNotifier {
        fn show(&self, request: Request) -> Task<Message> {
            self.shown.lock().expect("test mutex").push(request);
            Task::none()
        }

        fn dismiss(&self, ids: &[u32]) {
            self.dismissed.lock().expect("test mutex").extend(ids);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn call_toasts_name_the_caller_only_with_content_on() {
        use twicecat_core::api::UserId;
        let caller = UserId::from("@bob<b>:x");
        let shown = super::call_toast(Some("Bob"), &caller, true, true);
        assert_eq!(shown.title, "Bob");
        assert_eq!(shown.body, "@bob&lt;b&gt;:x is calling you");
        let quiet = super::call_toast(Some("Team\nroom"), &caller, false, true);
        assert_eq!(quiet.title, "Team\u{23ce}room");
        assert_eq!(quiet.body, "@bob&lt;b&gt;:x started a call");
        let hidden = super::call_toast(None, &caller, true, false);
        assert_eq!(hidden.title, crate::text_safety::NAME_PLACEHOLDER);
        assert_eq!(hidden.body, super::BODY_CALLING);
        assert_eq!(
            super::call_toast(Some("Team"), &caller, false, false).body,
            super::BODY_CALL_STARTED
        );
    }

    use twicecat_core::api::{EventId, MessageText, UserId};

    use super::*;

    fn view(kind: NotificationKind, is_dm: bool) -> NotificationView {
        NotificationView {
            room_id: RoomId::from("!r:x"),
            event_id: EventId::from("$e"),
            room_name: "Room".into(),
            sender: UserId::from("@alice:x"),
            sender_name: Some("Alice".into()),
            is_dm,
            kind,
            preview: Some(MessageText::from("hello there")),
        }
    }

    fn settings(desktop: bool, content: bool) -> UiSettings {
        UiSettings {
            desktop_notifications: desktop,
            show_message_content: content,
            ..UiSettings::default()
        }
    }

    #[test]
    fn should_show_only_when_unfocused_and_on() {
        // (focused, desktop on, expected)
        for (focused, on, expected) in [
            (false, true, true),
            (true, true, false),
            (false, false, false),
            (true, false, false),
        ] {
            assert_eq!(
                should_show(focused, &settings(on, true)),
                expected,
                "focused={focused} on={on}"
            );
        }
    }

    #[test]
    fn content_on_shows_sender_and_preview() {
        let group = build_toast(&view(NotificationKind::Message, false), true, None);
        assert_eq!(group.title, "Room");
        assert_eq!(group.body, "Alice: hello there");
        let dm = build_toast(&view(NotificationKind::Message, true), true, None);
        assert_eq!(dm.title, "Alice");
        assert_eq!(dm.body, "hello there");
        let invite = build_toast(&view(NotificationKind::Invite, false), true, None);
        assert_eq!(invite.body, "Alice invited you");
    }

    #[test]
    fn content_off_uses_the_fixed_bodies_and_never_the_preview() {
        for (kind, body) in [
            (NotificationKind::Message, BODY_NEW_MESSAGE),
            (NotificationKind::Encrypted, BODY_NEW_MESSAGE),
            (NotificationKind::Mention, BODY_MENTIONED),
            (NotificationKind::Invite, BODY_INVITED),
        ] {
            for is_dm in [false, true] {
                let toast = build_toast(&view(kind, is_dm), false, None);
                assert_eq!(toast.body, body);
                assert_eq!(toast.title, "Room", "the room name, not the sender");
                assert!(!toast.body.contains("hello"));
                assert!(!toast.title.contains("Alice"));
            }
        }
    }

    #[test]
    fn a_missing_preview_falls_back_to_the_fixed_body() {
        let mut v = view(NotificationKind::Mention, false);
        v.preview = None;
        assert_eq!(build_toast(&v, true, None).body, BODY_MENTIONED);
    }

    #[test]
    fn names_and_previews_are_sanitised() {
        let mut v = view(NotificationKind::Message, false);
        v.room_name = "Ro\nom\u{202E}x".into();
        v.sender_name = Some("Al\r\nice".into());
        v.preview = Some(MessageText::from("a\nb <b>bold</b> & <img src=x>"));
        let toast = build_toast(&v, true, None);
        assert!(!toast.title.contains(['\n', '\r', '\u{202E}']));
        assert!(!toast.body.contains(['\n', '\r']));
        assert!(!toast.body.contains('<'));
        assert!(
            toast
                .body
                .contains("&lt;b&gt;bold&lt;/b&gt; &amp; &lt;img src=x&gt;")
        );
    }

    #[test]
    fn a_blank_or_missing_sender_name_falls_back_to_the_cleaned_user_id() {
        let mut v = view(NotificationKind::Message, false);
        v.sender_name = Some("  \u{200B} ".into());
        v.sender = UserId::from("@bo\nb:x");
        let toast = build_toast(&v, true, None);
        assert!(toast.body.starts_with("@bo"));
        assert!(!toast.body.contains('\n'));
        v.sender_name = None;
        assert!(build_toast(&v, true, None).body.starts_with("@bo"));
    }

    #[test]
    fn long_text_is_capped() {
        let mut v = view(NotificationKind::Message, false);
        v.room_name = "r".repeat(500);
        v.sender_name = Some("s".repeat(500));
        v.preview = Some(MessageText::from("p".repeat(500)));
        let toast = build_toast(&v, true, None);
        assert!(toast.title.chars().count() <= MAX_TITLE_CHARS);
        assert!(toast.body.chars().count() <= MAX_SENDER_CHARS + MAX_PREVIEW_CHARS + ": ".len());
    }

    #[test]
    fn a_folded_burst_says_how_many_messages_in_either_mode() {
        for content in [true, false] {
            let toast = build_toast(&view(NotificationKind::Message, false), content, Some(3));
            assert_eq!(toast.body, "3 new messages");
            assert!(!toast.body.contains("hello"));
        }
    }

    #[test]
    fn toast_debug_is_redacted() {
        let toast = build_toast(&view(NotificationKind::Message, false), true, None);
        assert!(!format!("{toast:?}").contains("hello"));
    }

    #[test]
    fn folding_shows_one_per_room_per_window() {
        let room = RoomId::from("!a:x");
        let other = RoomId::from("!b:x");
        let t0 = Instant::now();
        let mut folding = Folding::default();
        assert_eq!(folding.admit(&room, t0), Delivery::New);
        // Before the OS answered, there is nothing to replace yet.
        assert_eq!(
            folding.admit(&room, t0 + Duration::from_secs(1)),
            Delivery::Fold {
                count: 2,
                replace: None
            }
        );
        folding.shown(&room, 41);
        assert_eq!(
            folding.admit(&room, t0 + Duration::from_secs(2)),
            Delivery::Fold {
                count: 3,
                replace: Some(41)
            }
        );
        // Another room has its own window.
        assert_eq!(
            folding.admit(&other, t0 + Duration::from_secs(2)),
            Delivery::New
        );
        // The window runs from the first message, not the last.
        assert_eq!(folding.admit(&room, t0 + FOLD_WINDOW), Delivery::New);
        assert_eq!(
            folding.admit(&room, t0 + FOLD_WINDOW + Duration::from_secs(1)),
            Delivery::Fold {
                count: 2,
                replace: None
            }
        );
    }

    #[test]
    fn folding_state_is_bounded() {
        let t0 = Instant::now();
        let mut folding = Folding::default();
        for i in 0..(MAX_FOLDED_ROOMS * 3) {
            folding.admit(&RoomId::from(format!("!r{i}:x")), t0);
        }
        assert!(folding.rooms.len() <= MAX_FOLDED_ROOMS);
    }

    #[test]
    fn the_header_menu_says_what_it_sets() {
        let labels: Vec<String> = HeaderMode::ALL.iter().map(ToString::to_string).collect();
        assert_eq!(
            labels,
            [
                "Notifications: All messages",
                "Notifications: Mentions and keywords",
                "Notifications: Mute",
                "Notifications: Use default",
            ]
        );
        for (mode, choice) in HeaderMode::ALL.iter().zip(ModeChoice::ALL) {
            assert_eq!(mode.0, choice);
        }
    }

    #[test]
    fn closers_fire_the_registered_receiver() {
        let mut closers = Closers::default();
        let (_, mut rx) = closers.register(7);
        closers.close(&[8]);
        assert_eq!(rx.try_recv(), Ok(None), "an unknown id is a no-op");
        closers.close(&[7]);
        assert_eq!(rx.try_recv(), Ok(Some(())));
    }

    #[test]
    fn registering_an_id_again_cancels_the_first_wait() {
        let mut closers = Closers::default();
        let (old, mut first) = closers.register(7);
        let (new, mut second) = closers.register(7);
        assert_ne!(old, new);
        assert!(first.try_recv().is_err(), "the old sender was dropped");
        // The old thread finishing must not remove the new entry.
        closers.finish(7, old);
        closers.close(&[7]);
        assert_eq!(second.try_recv(), Ok(Some(())));
    }

    #[test]
    fn finish_removes_only_its_own_entry() {
        let mut closers = Closers::default();
        let (generation, mut rx) = closers.register(7);
        closers.finish(7, generation);
        closers.close(&[7]);
        assert!(rx.try_recv().is_err(), "the sender went with the entry");
        assert!(closers.entries.is_empty());
    }

    fn texts(xml: &str) -> usize {
        xml.matches("<text").count()
    }

    #[test]
    fn toast_xml_is_todays_template() {
        assert_eq!(
            toast_xml("Alice", "hello"),
            "<toast duration=\"short\"><visual><binding template=\"ToastGeneric\">\
<text id=\"1\">Alice</text><text id=\"2\"></text><text id=\"3\">hello</text>\
</binding></visual><audio silent=\"true\"/></toast>"
        );
    }

    #[test]
    fn toast_xml_escapes_the_title_and_not_the_body_twice() {
        let xml = toast_xml("<b>&\"'", &escape_markup("a & <b>"));
        assert!(
            xml.contains("<text id=\"1\">&lt;b&gt;&amp;\"'</text>"),
            "{xml}"
        );
        assert!(
            xml.contains("<text id=\"3\">a &amp; &lt;b&gt;</text>"),
            "{xml}"
        );
    }

    #[test]
    fn toast_xml_drops_characters_xml_forbids() {
        let bad = "a\u{0}b\u{8}c\u{b}d\u{c}e\u{e}f\u{1F}g\u{FFFE}h\u{FFFF}i\tj\nk\rl";
        let xml = toast_xml(bad, &escape_markup(bad));
        let want = "abcdefghi\tj\nk\rl";
        assert!(
            xml.contains(&format!("<text id=\"1\">{want}</text>")),
            "{xml:?}"
        );
        assert!(
            xml.contains(&format!("<text id=\"3\">{want}</text>")),
            "{xml:?}"
        );
    }

    #[test]
    fn toast_xml_cannot_gain_an_element() {
        let hostile = "</text><text id=\"9\">";
        let xml = toast_xml(hostile, &escape_markup(hostile));
        assert_eq!(texts(&xml), 3, "{xml}");
    }

    #[test]
    fn toast_ids_are_never_zero() {
        use std::sync::atomic::AtomicU32;
        let counter = AtomicU32::new(u32::MAX);
        assert_eq!(next_toast_id(&counter), u32::MAX);
        assert_eq!(next_toast_id(&counter), 1);
        assert_eq!(next_toast_id(&AtomicU32::new(0)), 1);
    }

    /// The toast documents of the hostile inputs load (the body is always
    /// `escape_markup` output, as `toast_xml` requires), and a toast built
    /// from one reads its tag and group back. Nothing is shown.
    #[cfg(windows)]
    #[test]
    fn windows_accepts_the_toast_documents() {
        use windows::Data::Xml::Dom::XmlDocument;
        use windows::UI::Notifications::ToastNotification;
        use windows::core::HSTRING;

        let hostile = "</text><text id=\"9\">\u{0}\u{8}<b>&\"'\u{FFFE}";
        for (title, body) in [("Alice", "hello"), (hostile, &escape_markup(hostile))] {
            let doc = XmlDocument::new().expect("XmlDocument");
            doc.LoadXml(&HSTRING::from(toast_xml(title, body)))
                .expect("LoadXml accepts it");
            let toast = ToastNotification::CreateToastNotification(&doc).expect("toast");
            toast.SetTag(&HSTRING::from("42")).expect("SetTag");
            toast.SetGroup(&HSTRING::from(GROUP)).expect("SetGroup");
            assert_eq!(toast.Tag().expect("Tag"), "42");
            assert_eq!(toast.Group().expect("Group"), GROUP);
        }
    }

    #[test]
    fn shown_returns_a_rooms_ids_once() {
        let a = RoomId::from("!a:x");
        let b = RoomId::from("!b:x");
        let mut shown = Shown::default();
        shown.record(&a, 1);
        shown.record(&a, 1);
        shown.record(&a, 2);
        shown.record(&b, 3);
        assert_eq!(shown.take(&a), [1, 2]);
        assert!(shown.take(&a).is_empty());
        assert_eq!(shown.take(&b), [3]);
    }

    #[test]
    fn shown_is_bounded_and_take_all_empties_it() {
        let mut shown = Shown::default();
        for i in 0..(MAX_FOLDED_ROOMS * 3) {
            shown.record(&RoomId::from(format!("!r{i}:x")), i as u32);
        }
        assert!(shown.rooms.len() <= MAX_FOLDED_ROOMS);
        let last = RoomId::from(format!("!r{}:x", MAX_FOLDED_ROOMS * 3 - 1));
        for id in 0..(MAX_IDS_PER_ROOM as u32 * 3) {
            shown.record(&last, id);
        }
        assert!(shown.take(&last).len() <= MAX_IDS_PER_ROOM);
        assert!(!shown.take_all().is_empty());
        assert!(shown.take_all().is_empty());
        shown.record(&last, 1);
        shown.clear();
        assert!(shown.take(&last).is_empty());
    }

    #[test]
    fn forgetting_a_room_makes_its_next_notification_new() {
        let room = RoomId::from("!a:x");
        let other = RoomId::from("!b:x");
        let t0 = Instant::now();
        let mut folding = Folding::default();
        folding.admit(&room, t0);
        folding.shown(&room, 41);
        folding.admit(&other, t0);
        folding.forget(&room);
        let soon = t0 + Duration::from_secs(1);
        assert_eq!(folding.admit(&room, soon), Delivery::New);
        assert_eq!(
            folding.admit(&other, soon),
            Delivery::Fold {
                count: 2,
                replace: None
            }
        );
    }

    #[test]
    fn mode_choices_map_to_the_right_modes() {
        assert_eq!(ModeChoice::Default.mode(), None);
        assert_eq!(
            ModeChoice::Mute.mode(),
            Some(RoomNotificationModeView::Mute)
        );
        for choice in ModeChoice::ALL {
            assert_eq!(ModeChoice::from_mode(choice.mode()), choice);
        }
        assert_eq!(
            muted_mark(Some(RoomNotificationModeView::Mute)),
            Some("Muted")
        );
        assert_eq!(muted_mark(None), None);
        assert_eq!(
            muted_mark(Some(RoomNotificationModeView::AllMessages)),
            None
        );
    }
}

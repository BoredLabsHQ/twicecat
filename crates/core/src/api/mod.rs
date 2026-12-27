//! The commands-in / events-out API of the core. SDK-free, enforced by
//! `scripts/check-core-api.sh`.

use std::fmt;
use std::path::PathBuf;

mod audio;
mod call;
mod diff;
pub mod input;
mod media;
mod rooms;
mod security;
pub mod sidebar;
mod types;
mod updates;
mod video;

pub use audio::{
    AUDIO_FRAME_LEN, AudioBackend, AudioDevice, AudioDeviceId, AudioDevices, AudioProcessing,
    AudioSettings, AudioStats, CallSounds, CleaningAnnouncement, EnhancerBackend, GpuBackend,
    GpuEnhancement, InputLevel, InputMode, NoiseSuppression, NsLevel, PushToTalkBindings,
    RemoteCleaning, SkipCleaned, VirtualAudio, VoiceCleaning, defaults, limits,
};
pub use call::{
    CallEndReason, CallIntent, CallMemberView, CallState, CleaningStatus, MAX_CALL_MEMBERS,
    Participant, ParticipantId, SkipReason, SoundSource,
};
pub use diff::ListDiff;
pub use media::{
    AttachmentData, MediaBytes, MediaContent, MediaKind, MediaSize, OutgoingAttachment,
    UploadProgress, UploadThumbnail,
};
pub use rooms::{
    CreateRoomRequest, DensityChoice, MAX_SAVED_SHORTCUTS, MAX_SHORTCUT_TEXT_BYTES,
    MAX_SPACE_ROOMS, MembershipView, NotificationKind, NotificationSettingsView, NotificationView,
    OwnProfileView, PowerLevelView, Role, RoomDetailsView, RoomListChoice, RoomMemberView,
    RoomNotificationModeView, RoomPermissions, RoomSortChoice, RoomVisibility, SpaceUnreadView,
    SpaceView, SpacesRailChoice, ThemeChoice, ThemeName, ThemeNameError, ThreadSummaryView,
    UiSettings, UnreadCountsView, UpdateCheckChoice, is_valid_shortcut_text,
};
pub use security::{
    CancelReason, CrossSigning, DeviceSummary, DeviceTrust, DeviceVerification, QrImage,
    ReauthAction, RecoveryKey, RecoveryProgress, RecoveryStatus, SasEmoji, SecurityStatus, Shield,
    ShieldCode, UserTrust, UtdReason, VerificationId, VerificationPeer, VerificationPhase,
};
pub use sidebar::{
    CustomSection, FolderLayout, RailEntry, SectionKey, SidebarLabel, SidebarLabelError,
    SidebarLayout, SidebarRead, SpaceLayout,
};
pub use types::{
    ActionKind, AuthUrl, AvatarId, AvatarImage, Block, CoreError, DeviceId, Draft, EventId, Inline,
    ItemActions, Member, MentionRef, MentionTarget, MessageDetails, MessageKind, MessagePreview,
    MessageText, OutgoingMessage, PaginationState, Password, PlaceholderKind, ReactionGroup,
    ReplyPreview, ReplyState, RichText, RoomEncryption, RoomId, RoomListQuery, RoomListTab,
    RoomSummary, RoomTagView, SendFailure, SendStatus, StateChange, SyncState, TextFormat,
    TextStyle, TimelineItem, TimelineItemKind, TypingUser, UserId,
};
pub use updates::{UPDATE_CHECK_INTERVAL, UpdateMechanism, is_newer_version, update_check_due};
pub use video::{
    CameraCapture, CameraFormat, CodecLimits, DegradationChoice, EncoderBackend, EncoderChoice,
    LayerTuning, LocalVideo, QualityLimitation, SCALABILITY_MODES, ScreenSource, ScreenSourceId,
    ScreenSourceKind, ScreenSources, ScreenThumbnail, TEST_PATTERN_ID, VideoAdjustment,
    VideoBackend, VideoCodec, VideoCodecChoice, VideoDevice, VideoDeviceId, VideoDevices,
    VideoDirection, VideoEncoderInfo, VideoEncoders, VideoFeed, VideoFeedSender, VideoFrame,
    VideoKind, VideoMatrix, VideoMode, VideoPixelFormat, VideoPlane, VideoQuality, VideoRange,
    VideoSettings, VideoStats, VideoTrackId, VideoTrackStats, VideoTrackView, VideoTuning,
    video_limits,
};

/// `Debug` hides user content, so a command can be logged. An `item_id` is a
/// `TimelineItem::id`. An optional `password` is needed only after
/// [`CoreEvent::ReauthRequired`].
#[derive(Clone)]
pub enum Command {
    RestoreSession,
    LoginPassword {
        /// Localpart or full MXID.
        username: String,
        password: Password,
        /// Server name or homeserver URL; taken from the MXID when `None`.
        server: Option<String>,
    },
    LoginOAuth {
        /// Server name or homeserver URL.
        server: String,
    },
    CancelOAuth,
    SelectRoom(RoomId),
    /// Plain text to the selected room; see also [`Command::Send`].
    SendMessage {
        text: MessageText,
    },
    SetRoomListQuery(RoomListQuery),
    LoadMoreRooms,
    /// Each ID is answered by one [`CoreEvent::Avatar`].
    FetchAvatars(Vec<AvatarId>),
    Send(OutgoingMessage),
    Edit {
        item_id: String,
        /// The new content; its `room_id` names the room.
        message: OutgoingMessage,
    },
    Redact {
        room_id: RoomId,
        item_id: String,
        reason: Option<MessageText>,
    },
    ToggleReaction {
        room_id: RoomId,
        item_id: String,
        key: String,
    },
    RetrySend {
        room_id: RoomId,
        item_id: String,
    },
    DiscardSend {
        room_id: RoomId,
        item_id: String,
    },
    PaginateBackwards {
        room_id: RoomId,
    },
    /// Send a read receipt for the newest event.
    MarkRead {
        room_id: RoomId,
        /// Also move the read marker.
        fully_read: bool,
    },
    /// Move only the private fully-read marker to the newest event, without
    /// sending a public read receipt.
    MoveReadMarker {
        room_id: RoomId,
    },
    SetTyping {
        room_id: RoomId,
        typing: bool,
    },
    SearchMembers {
        room_id: RoomId,
        query: String,
    },
    SaveDraft {
        room_id: RoomId,
        /// `None` clears it.
        draft: Option<Draft>,
    },
    /// The new key comes back once as [`CoreEvent::RecoveryKeyReady`].
    EnableRecovery,
    Recover {
        /// The recovery key or the passphrase.
        key: RecoveryKey,
    },
    /// The new key comes back once as [`CoreEvent::RecoveryKeyReady`].
    ChangeRecoveryKey,
    BootstrapCrossSigning {
        password: Option<Password>,
    },
    ResetIdentity {
        password: Option<Password>,
    },
    /// Abort a reset that waits for approval in the browser.
    CancelIdentityReset,
    RequestSelfVerification,
    RequestDeviceVerification {
        device_id: DeviceId,
    },
    /// Runs in a direct message with the user.
    RequestUserVerification {
        user_id: UserId,
    },
    AcceptVerification {
        id: VerificationId,
    },
    /// Switch from the shown QR code to comparing emoji.
    StartSas {
        id: VerificationId,
    },
    /// The user confirms that the other device shows success after scanning.
    ConfirmQrScanned {
        id: VerificationId,
    },
    ConfirmSas {
        id: VerificationId,
    },
    SasMismatch {
        id: VerificationId,
    },
    /// Also declines an incoming request.
    CancelVerification {
        id: VerificationId,
    },
    ListDevices,
    RenameDevice {
        device_id: DeviceId,
        name: String,
    },
    SignOutDevices {
        device_ids: Vec<DeviceId>,
        password: Option<Password>,
    },
    /// Report [`CoreEvent::UserTrust`] for a user now and on every change.
    WatchUserTrust {
        user_id: UserId,
    },
    FetchMedia {
        room_id: RoomId,
        item_id: String,
        size: MediaSize,
    },
    /// Answered by [`CoreEvent::MediaSaved`] or an [`ActionKind::Media`]
    /// failure.
    SaveMedia {
        room_id: RoomId,
        item_id: String,
        path: PathBuf,
    },
    /// The room must be selected (else `NoRoomSelected`) and a `thread_root`
    /// open (else `NotAllowed`). Failures are `ActionFailed { Upload, .. }`.
    SendAttachment(OutgoingAttachment),
    /// `None` goes back to the account default.
    SetRoomNotificationMode {
        room_id: RoomId,
        mode: Option<RoomNotificationModeView>,
    },
    /// `None` removes the tag. A room has at most one, so setting one replaces
    /// the other.
    SetRoomTag {
        room_id: RoomId,
        tag: Option<RoomTagView>,
    },
    SetDefaultNotificationMode {
        /// Direct messages, else group rooms.
        one_to_one: bool,
        mode: RoomNotificationModeView,
    },
    AddKeyword {
        /// 1-64 characters.
        keyword: String,
    },
    RemoveKeyword {
        keyword: String,
    },
    CreateRoom(CreateRoomRequest),
    /// Reuses an existing direct message; answered by
    /// [`CoreEvent::RoomCreated`].
    CreateDm {
        user_id: UserId,
    },
    JoinRoom {
        /// `#alias:server`, `!id:server` or a `matrix.to` link.
        target: String,
        /// Servers to try when joining by ID.
        via: Vec<String>,
    },
    AcceptInvite {
        room_id: RoomId,
    },
    DeclineInvite {
        room_id: RoomId,
    },
    InviteUser {
        room_id: RoomId,
        user_id: UserId,
    },
    LeaveRoom {
        room_id: RoomId,
    },
    /// Report [`CoreEvent::RoomDetails`] for a room now and on every change.
    OpenRoomDetails {
        room_id: RoomId,
    },
    SetRoomName {
        room_id: RoomId,
        name: String,
    },
    SetRoomTopic {
        room_id: RoomId,
        /// `None` clears it.
        topic: Option<String>,
    },
    SetRoomAvatar {
        room_id: RoomId,
        data: MediaBytes,
        mimetype: String,
    },
    /// This cannot be undone.
    EnableRoomEncryption {
        room_id: RoomId,
    },
    ListRoomMembers {
        room_id: RoomId,
    },
    SetDisplayName {
        name: String,
    },
    SetAvatar {
        data: MediaBytes,
        mimetype: String,
    },
    RemoveAvatar,
    /// Opens a second timeline, closing any other thread.
    ///
    /// The thread's items have IDs of the form `thread:{root}:{n}`; an item
    /// command for a thread that is not open fails with `ItemNotFound`.
    OpenThread {
        room_id: RoomId,
        root: EventId,
    },
    CloseThread,
    PaginateThread {
        room_id: RoomId,
        root: EventId,
    },
    /// Also deletes the local session.
    Logout,
    Shutdown,

    /// Join or start the room's MatrixRTC session, leaving the current call
    /// first.
    JoinCall {
        room_id: RoomId,
        intent: CallIntent,
    },
    LeaveCall,
    /// For every device of this user.
    DeclineCall {
        room_id: RoomId,
    },
    /// Stops the ringtone, not the rings; a later ring sounds again.
    SilenceRinging,
    SetMicMuted(bool),
    /// Plays nothing and mutes the microphone.
    SetDeafened(bool),
    /// From any source (hotkey, gamepad, window key). Ignored unless the input
    /// mode is push-to-talk.
    PushToTalk {
        pressed: bool,
    },
    /// Remembered across calls.
    SetUserVolume {
        user_id: UserId,
        source: SoundSource,
        /// 0 to 200; 100 is unchanged.
        percent: u16,
    },
    /// Remembered across calls.
    SetUserCleaning {
        user_id: UserId,
        cleaning: VoiceCleaning,
    },
    ListAudioDevices,
    GetAudioSettings,
    /// Answered by [`CoreEvent::GpuEnhancement`]; the first probe takes about a
    /// second.
    ProbeGpuEnhancement,

    /// Answered by [`CoreEvent::UpdateAvailable`] or [`CoreEvent::UpToDate`],
    /// or by nothing when GitHub gives no answer. Downloads nothing.
    CheckForUpdates,
    /// Check once a day from now on, first when one is due after
    /// `last_checked_at` (seconds since the Unix epoch, 0 for never). Each
    /// check is announced by [`CoreEvent::UpdateChecked`]. Replaces an earlier
    /// schedule.
    ScheduleUpdateChecks {
        last_checked_at: u64,
    },
    StopUpdateChecks,
    /// Download, verify and swap in the AppImage announced as `installable`;
    /// answered by [`CoreEvent::UpdateInstalled`] or
    /// [`CoreEvent::UpdateInstallFailed`].
    InstallUpdate,
    /// Replaces all of them: validated, applied (also to a running call), saved
    /// and echoed as [`CoreEvent::AudioSettings`].
    UpdateAudioSettings(AudioSettings),
    /// Opens the microphone without a call, for the level meter.
    StartMicTest {
        /// Play the processed microphone back.
        loopback: bool,
    },
    StopMicTest,

    ListVideoDevices,
    /// For our own picker; empty with `system_picker` where the system shows
    /// its own.
    ListScreenSources,
    StartCamera {
        /// `None` uses the camera in the settings, else the default.
        device: Option<VideoDeviceId>,
        quality: VideoQuality,
    },
    StopCamera,
    /// One share at a time.
    StartScreenShare {
        /// `None` where the system shows its own picker.
        source: Option<ScreenSourceId>,
        quality: VideoQuality,
        /// Also send the shared sound, without our own call's.
        audio: bool,
    },
    StopScreenShare,
    /// The size on screen in physical pixels, so the call server sends the
    /// right layer.
    SetVideoView {
        track: VideoTrackId,
        width: u32,
        height: u32,
        visible: bool,
    },
    GetVideoSettings,
    /// Validated, applied, saved and echoed as [`CoreEvent::VideoSettings`].
    UpdateVideoSettings(VideoSettings),
    ProbeVideoEncoders,
    /// Opens the camera without a call.
    StartCameraPreview {
        /// `None` uses the camera in the settings, else the default.
        device: Option<VideoDeviceId>,
        quality: VideoQuality,
    },
    StopCameraPreview,
}

// Manual impl: user content must not reach logs.
impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RestoreSession => f.write_str("RestoreSession"),
            Self::LoginPassword {
                username,
                password,
                server,
            } => f
                .debug_struct("LoginPassword")
                .field("username", username)
                .field("password", password)
                .field("server", server)
                .finish(),
            Self::LoginOAuth { server } => f
                .debug_struct("LoginOAuth")
                .field("server", server)
                .finish(),
            Self::CancelOAuth => f.write_str("CancelOAuth"),
            Self::SelectRoom(room) => f.debug_tuple("SelectRoom").field(room).finish(),
            Self::SendMessage { text } => {
                f.debug_struct("SendMessage").field("text", text).finish()
            }
            Self::SetRoomListQuery(query) => {
                f.debug_tuple("SetRoomListQuery").field(query).finish()
            }
            Self::LoadMoreRooms => f.write_str("LoadMoreRooms"),
            Self::FetchAvatars(ids) => f.debug_tuple("FetchAvatars").field(ids).finish(),
            Self::Send(message) => f.debug_tuple("Send").field(message).finish(),
            Self::Edit { item_id, message } => f
                .debug_struct("Edit")
                .field("item_id", item_id)
                .field("message", message)
                .finish(),
            Self::Redact {
                room_id,
                item_id,
                reason,
            } => f
                .debug_struct("Redact")
                .field("room_id", room_id)
                .field("item_id", item_id)
                .field("reason", reason)
                .finish(),
            Self::ToggleReaction {
                room_id,
                item_id,
                key,
            } => f
                .debug_struct("ToggleReaction")
                .field("room_id", room_id)
                .field("item_id", item_id)
                .field("key", &format_args!("<redacted, {} bytes>", key.len()))
                .finish(),
            Self::RetrySend { room_id, item_id } => f
                .debug_struct("RetrySend")
                .field("room_id", room_id)
                .field("item_id", item_id)
                .finish(),
            Self::DiscardSend { room_id, item_id } => f
                .debug_struct("DiscardSend")
                .field("room_id", room_id)
                .field("item_id", item_id)
                .finish(),
            Self::PaginateBackwards { room_id } => f
                .debug_struct("PaginateBackwards")
                .field("room_id", room_id)
                .finish(),
            Self::MarkRead {
                room_id,
                fully_read,
            } => f
                .debug_struct("MarkRead")
                .field("room_id", room_id)
                .field("fully_read", fully_read)
                .finish(),
            Self::MoveReadMarker { room_id } => f
                .debug_struct("MoveReadMarker")
                .field("room_id", room_id)
                .finish(),
            Self::SetTyping { room_id, typing } => f
                .debug_struct("SetTyping")
                .field("room_id", room_id)
                .field("typing", typing)
                .finish(),
            Self::SearchMembers { room_id, query } => f
                .debug_struct("SearchMembers")
                .field("room_id", room_id)
                .field("query", &format_args!("<redacted, {} bytes>", query.len()))
                .finish(),
            Self::SaveDraft { room_id, draft } => f
                .debug_struct("SaveDraft")
                .field("room_id", room_id)
                .field("draft", draft)
                .finish(),
            Self::EnableRecovery => f.write_str("EnableRecovery"),
            Self::Recover { key } => f.debug_struct("Recover").field("key", key).finish(),
            Self::ChangeRecoveryKey => f.write_str("ChangeRecoveryKey"),
            Self::BootstrapCrossSigning { password } => f
                .debug_struct("BootstrapCrossSigning")
                .field("password", password)
                .finish(),
            Self::ResetIdentity { password } => f
                .debug_struct("ResetIdentity")
                .field("password", password)
                .finish(),
            Self::CancelIdentityReset => f.write_str("CancelIdentityReset"),
            Self::RequestSelfVerification => f.write_str("RequestSelfVerification"),
            Self::RequestDeviceVerification { device_id } => f
                .debug_struct("RequestDeviceVerification")
                .field("device_id", device_id)
                .finish(),
            Self::RequestUserVerification { user_id } => f
                .debug_struct("RequestUserVerification")
                .field("user_id", user_id)
                .finish(),
            Self::AcceptVerification { id } => f
                .debug_struct("AcceptVerification")
                .field("id", id)
                .finish(),
            Self::StartSas { id } => f.debug_struct("StartSas").field("id", id).finish(),
            Self::ConfirmQrScanned { id } => {
                f.debug_struct("ConfirmQrScanned").field("id", id).finish()
            }
            Self::ConfirmSas { id } => f.debug_struct("ConfirmSas").field("id", id).finish(),
            Self::SasMismatch { id } => f.debug_struct("SasMismatch").field("id", id).finish(),
            Self::CancelVerification { id } => f
                .debug_struct("CancelVerification")
                .field("id", id)
                .finish(),
            Self::ListDevices => f.write_str("ListDevices"),
            Self::RenameDevice { device_id, name } => f
                .debug_struct("RenameDevice")
                .field("device_id", device_id)
                .field("name", name)
                .finish(),
            Self::SignOutDevices {
                device_ids,
                password,
            } => f
                .debug_struct("SignOutDevices")
                .field("device_ids", device_ids)
                .field("password", password)
                .finish(),
            Self::WatchUserTrust { user_id } => f
                .debug_struct("WatchUserTrust")
                .field("user_id", user_id)
                .finish(),
            Self::FetchMedia {
                room_id,
                item_id,
                size,
            } => f
                .debug_struct("FetchMedia")
                .field("room_id", room_id)
                .field("item_id", item_id)
                .field("size", size)
                .finish(),
            Self::SaveMedia {
                room_id, item_id, ..
            } => f
                .debug_struct("SaveMedia")
                .field("room_id", room_id)
                .field("item_id", item_id)
                .field("path", &format_args!("<redacted>"))
                .finish(),
            Self::SendAttachment(attachment) => {
                f.debug_tuple("SendAttachment").field(attachment).finish()
            }
            Self::SetRoomNotificationMode { room_id, mode } => f
                .debug_struct("SetRoomNotificationMode")
                .field("room_id", room_id)
                .field("mode", mode)
                .finish(),
            Self::SetRoomTag { room_id, tag } => f
                .debug_struct("SetRoomTag")
                .field("room_id", room_id)
                .field("tag", tag)
                .finish(),
            Self::SetDefaultNotificationMode { one_to_one, mode } => f
                .debug_struct("SetDefaultNotificationMode")
                .field("one_to_one", one_to_one)
                .field("mode", mode)
                .finish(),
            Self::AddKeyword { keyword } => f
                .debug_struct("AddKeyword")
                .field(
                    "keyword",
                    &format_args!("<redacted, {} bytes>", keyword.len()),
                )
                .finish(),
            Self::RemoveKeyword { keyword } => f
                .debug_struct("RemoveKeyword")
                .field(
                    "keyword",
                    &format_args!("<redacted, {} bytes>", keyword.len()),
                )
                .finish(),
            Self::CreateRoom(request) => f.debug_tuple("CreateRoom").field(request).finish(),
            Self::CreateDm { user_id } => f
                .debug_struct("CreateDm")
                .field("user_id", user_id)
                .finish(),
            Self::JoinRoom { target, via } => f
                .debug_struct("JoinRoom")
                .field(
                    "target",
                    &format_args!("<redacted, {} bytes>", target.len()),
                )
                .field("via", via)
                .finish(),
            Self::AcceptInvite { room_id } => f
                .debug_struct("AcceptInvite")
                .field("room_id", room_id)
                .finish(),
            Self::DeclineInvite { room_id } => f
                .debug_struct("DeclineInvite")
                .field("room_id", room_id)
                .finish(),
            Self::InviteUser { room_id, user_id } => f
                .debug_struct("InviteUser")
                .field("room_id", room_id)
                .field("user_id", user_id)
                .finish(),
            Self::LeaveRoom { room_id } => f
                .debug_struct("LeaveRoom")
                .field("room_id", room_id)
                .finish(),
            Self::OpenRoomDetails { room_id } => f
                .debug_struct("OpenRoomDetails")
                .field("room_id", room_id)
                .finish(),
            Self::SetRoomName { room_id, name } => f
                .debug_struct("SetRoomName")
                .field("room_id", room_id)
                .field("name", &format_args!("<redacted, {} bytes>", name.len()))
                .finish(),
            Self::SetRoomTopic { room_id, topic } => f
                .debug_struct("SetRoomTopic")
                .field("room_id", room_id)
                .field("topic_bytes", &topic.as_ref().map(String::len))
                .finish(),
            Self::SetRoomAvatar {
                room_id,
                data,
                mimetype,
            } => f
                .debug_struct("SetRoomAvatar")
                .field("room_id", room_id)
                .field("data", data)
                .field("mimetype", mimetype)
                .finish(),
            Self::EnableRoomEncryption { room_id } => f
                .debug_struct("EnableRoomEncryption")
                .field("room_id", room_id)
                .finish(),
            Self::ListRoomMembers { room_id } => f
                .debug_struct("ListRoomMembers")
                .field("room_id", room_id)
                .finish(),
            Self::SetDisplayName { name } => f
                .debug_struct("SetDisplayName")
                .field("name", &format_args!("<redacted, {} bytes>", name.len()))
                .finish(),
            Self::SetAvatar { data, mimetype } => f
                .debug_struct("SetAvatar")
                .field("data", data)
                .field("mimetype", mimetype)
                .finish(),
            Self::RemoveAvatar => f.write_str("RemoveAvatar"),
            Self::OpenThread { room_id, root } => f
                .debug_struct("OpenThread")
                .field("room_id", room_id)
                .field("root", root)
                .finish(),
            Self::CloseThread => f.write_str("CloseThread"),
            Self::PaginateThread { room_id, root } => f
                .debug_struct("PaginateThread")
                .field("room_id", room_id)
                .field("root", root)
                .finish(),
            Self::Logout => f.write_str("Logout"),
            Self::Shutdown => f.write_str("Shutdown"),
            Self::JoinCall { room_id, intent } => f
                .debug_struct("JoinCall")
                .field("room_id", room_id)
                .field("intent", intent)
                .finish(),
            Self::LeaveCall => f.write_str("LeaveCall"),
            Self::SilenceRinging => f.write_str("SilenceRinging"),
            Self::DeclineCall { room_id } => f
                .debug_struct("DeclineCall")
                .field("room_id", room_id)
                .finish(),
            Self::SetMicMuted(muted) => f.debug_tuple("SetMicMuted").field(muted).finish(),
            Self::SetDeafened(deafened) => f.debug_tuple("SetDeafened").field(deafened).finish(),
            Self::PushToTalk { pressed } => f
                .debug_struct("PushToTalk")
                .field("pressed", pressed)
                .finish(),
            Self::SetUserVolume {
                user_id,
                source,
                percent,
            } => f
                .debug_struct("SetUserVolume")
                .field("user_id", user_id)
                .field("source", source)
                .field("percent", percent)
                .finish(),
            Self::SetUserCleaning { user_id, cleaning } => f
                .debug_struct("SetUserCleaning")
                .field("user_id", user_id)
                .field("cleaning", cleaning)
                .finish(),
            Self::ListAudioDevices => f.write_str("ListAudioDevices"),
            Self::GetAudioSettings => f.write_str("GetAudioSettings"),
            Self::ProbeGpuEnhancement => f.write_str("ProbeGpuEnhancement"),
            Self::CheckForUpdates => f.write_str("CheckForUpdates"),
            Self::ScheduleUpdateChecks { last_checked_at } => f
                .debug_struct("ScheduleUpdateChecks")
                .field("last_checked_at", last_checked_at)
                .finish(),
            Self::StopUpdateChecks => f.write_str("StopUpdateChecks"),
            Self::InstallUpdate => f.write_str("InstallUpdate"),
            Self::UpdateAudioSettings(settings) => f
                .debug_tuple("UpdateAudioSettings")
                .field(settings)
                .finish(),
            Self::StartMicTest { loopback } => f
                .debug_struct("StartMicTest")
                .field("loopback", loopback)
                .finish(),
            Self::StopMicTest => f.write_str("StopMicTest"),
            Self::ListVideoDevices => f.write_str("ListVideoDevices"),
            Self::ListScreenSources => f.write_str("ListScreenSources"),
            Self::StartCamera { device, quality } => f
                .debug_struct("StartCamera")
                .field("device", device)
                .field("quality", quality)
                .finish(),
            Self::StopCamera => f.write_str("StopCamera"),
            Self::StartScreenShare {
                source,
                quality,
                audio,
            } => f
                .debug_struct("StartScreenShare")
                .field("source", source)
                .field("quality", quality)
                .field("audio", audio)
                .finish(),
            Self::StopScreenShare => f.write_str("StopScreenShare"),
            Self::SetVideoView {
                track,
                width,
                height,
                visible,
            } => f
                .debug_struct("SetVideoView")
                .field("track", track)
                .field("width", width)
                .field("height", height)
                .field("visible", visible)
                .finish(),
            Self::GetVideoSettings => f.write_str("GetVideoSettings"),
            Self::UpdateVideoSettings(settings) => f
                .debug_tuple("UpdateVideoSettings")
                .field(settings)
                .finish(),
            Self::ProbeVideoEncoders => f.write_str("ProbeVideoEncoders"),
            Self::StartCameraPreview { device, quality } => f
                .debug_struct("StartCameraPreview")
                .field("device", device)
                .field("quality", quality)
                .finish(),
            Self::StopCameraPreview => f.write_str("StopCameraPreview"),
        }
    }
}

#[derive(Clone, Debug)]
pub enum CoreEvent {
    NoSession,
    LoggedIn {
        user_id: UserId,
        device_id: DeviceId,
        restored: bool,
    },
    LoginFailed(CoreError),
    OAuthUrl(AuthUrl),
    LoggedOut,
    /// The server rejected the session token.
    SessionExpired,
    SyncState(SyncState),
    RoomListChanged(Vec<ListDiff<RoomSummary>>),
    RoomListLoaded {
        /// As the server reported it, when known.
        total_rooms: Option<u32>,
    },
    /// Answer to [`Command::FetchAvatars`] for one avatar.
    Avatar {
        id: AvatarId,
        /// `None` when it is unavailable.
        image: Option<AvatarImage>,
    },
    /// Selected room's timeline changed.
    TimelineDiff {
        room_id: RoomId,
        diffs: Vec<ListDiff<TimelineItem>>,
    },
    SendFailed {
        room_id: RoomId,
        error: CoreError,
    },
    Pagination {
        room_id: RoomId,
        state: PaginationState,
    },
    /// Other users only; replaces the previous list.
    Typing {
        room_id: RoomId,
        users: Vec<TypingUser>,
    },
    /// Answer to [`Command::SearchMembers`].
    Members {
        room_id: RoomId,
        /// The query this answers; a [`MessageText`], so that `Debug` hides it.
        query: MessageText,
        members: Vec<Member>,
    },
    /// Sent after the opened room's first timeline items, only when it has a
    /// draft.
    DraftLoaded {
        room_id: RoomId,
        draft: Draft,
    },
    /// `room_id` is empty for actions that belong to no room (recovery,
    /// devices).
    ActionFailed {
        room_id: RoomId,
        action: ActionKind,
        error: CoreError,
    },
    /// Sent after login or restore and on every change.
    Security(SecurityStatus),
    RecoveryProgress(RecoveryProgress),
    /// Show it once; the core never stores it.
    RecoveryKeyReady(RecoveryKey),
    Recovered,
    /// The reset succeeded and the next security command may start. Sent after
    /// the new [`CoreEvent::Security`] status, which cannot mark the end
    /// itself: on a new account it can equal the old one.
    IdentityReset,
    /// The action needs the account password; resend the command with it.
    ReauthRequired {
        action: ReauthAction,
    },
    /// Open it in a browser to approve the action (OAuth sessions).
    OpenAccountManagement(AuthUrl),
    VerificationRequested {
        id: VerificationId,
        peer: VerificationPeer,
    },
    Verification {
        id: VerificationId,
        phase: VerificationPhase,
    },
    /// Answer to [`Command::ListDevices`].
    Devices(Vec<DeviceSummary>),
    UserTrust {
        user_id: UserId,
        trust: UserTrust,
    },
    /// Answer to [`Command::FetchMedia`].
    Media {
        room_id: RoomId,
        item_id: String,
        size: MediaSize,
        result: Result<MediaBytes, CoreError>,
    },
    MediaSaved {
        room_id: RoomId,
        item_id: String,
    },
    /// Sent after login or restore.
    MediaLimits {
        /// `None` when the server gives no limit.
        max_upload_bytes: Option<u64>,
    },
    /// The front end decides whether to show it.
    Notification(NotificationView),
    /// Sent after login or restore and on every change.
    NotificationSettings(NotificationSettingsView),
    /// Over all joined, non-muted rooms, for the tray badge.
    UnreadTotals {
        notifications: u64,
        highlights: u64,
    },
    /// Over all joined rooms, muted ones left out. Sent at most once a second,
    /// only on a change.
    SpaceUnread {
        /// Top-level spaces and sub-spaces.
        spaces: Vec<SpaceUnreadView>,
        /// Rooms in no space, direct messages included.
        outside: UnreadCountsView,
    },
    /// Answer to [`Command::CreateRoom`] and [`Command::CreateDm`], also when
    /// the direct message existed.
    RoomCreated {
        room_id: RoomId,
    },
    /// Answer to [`Command::JoinRoom`] and [`Command::AcceptInvite`].
    RoomJoined {
        room_id: RoomId,
    },
    /// Answers [`Command::OpenRoomDetails`]; sent again on every change.
    RoomDetails(RoomDetailsView),
    /// Answer to [`Command::ListRoomMembers`].
    RoomMembers {
        room_id: RoomId,
        /// Sorted by role, then name; at most 5,000.
        members: Vec<RoomMemberView>,
        truncated: bool,
    },
    /// Sent after login or restore and on every change.
    OwnProfile(OwnProfileView),
    Spaces(Vec<SpaceView>),
    ThreadDiff {
        room_id: RoomId,
        root: EventId,
        diffs: Vec<ListDiff<TimelineItem>>,
    },
    ThreadPagination {
        room_id: RoomId,
        root: EventId,
        state: PaginationState,
    },
    Error(CoreError),

    CallState(CallState),
    /// Including this device.
    CallParticipants {
        room_id: RoomId,
        diffs: Vec<ListDiff<Participant>>,
    },
    /// Sent when the device count or the set of people changes. Zero
    /// `participants` means the call ended.
    ActiveCall {
        room_id: RoomId,
        /// Devices, not people.
        participants: u32,
        /// Distinct users in join order, at most [`MAX_CALL_MEMBERS`]. Who
        /// speaks or is muted is known only for our own call
        /// ([`CoreEvent::CallParticipants`]).
        members: Vec<CallMemberView>,
    },
    /// A `ring` plays a ringtone ([`AudioSettings::ringtone`]) until
    /// [`CoreEvent::RingingStopped`], a joined call or
    /// [`Command::SilenceRinging`]; never while this device is in a call.
    ///
    /// Without `ring`, a call merely started in a group room.
    IncomingCall {
        room_id: RoomId,
        caller: UserId,
        intent: CallIntent,
        ring: bool,
    },
    /// Someone declined our ring.
    CallDeclined {
        room_id: RoomId,
        user_id: UserId,
    },
    /// Declined (maybe on another device), answered or timed out.
    RingingStopped {
        room_id: RoomId,
    },
    /// Answers [`Command::ListAudioDevices`]; also sent after a hot-plug.
    AudioDevices(AudioDevices),
    /// The effective settings, after validation.
    AudioSettings(AudioSettings),
    /// About 20 Hz while the microphone is open.
    InputLevel(InputLevel),
    /// About 1 Hz while the microphone is open.
    AudioStats(AudioStats),
    /// `Some(loopback)` while the mic test holds the microphone open. Sent after
    /// each [`Command::StartMicTest`] and [`Command::StopMicTest`], and when a
    /// running test ends by itself.
    MicTest(Option<bool>),
    /// Answers [`Command::ProbeGpuEnhancement`]; also sent when where
    /// DeepFilterNet3 runs changes.
    GpuEnhancement(GpuEnhancement),

    UpdateAvailable {
        /// Such as `0.2.0`.
        version: String,
        /// `<repository>/releases/tag/v<version>` on github.com.
        url: String,
        /// This AppImage can install it itself ([`Command::InstallUpdate`]).
        installable: bool,
    },
    UpToDate,
    /// The new version runs after a restart.
    UpdateInstalled {
        version: String,
    },
    /// The running AppImage is unchanged.
    UpdateInstallFailed,
    /// A scheduled check is being sent now; the app stores the time.
    UpdateChecked {
        /// Seconds since the Unix epoch.
        at: u64,
    },

    /// Answers [`Command::ListVideoDevices`]; also sent after a hot-plug.
    VideoDevices(VideoDevices),
    ScreenSources(ScreenSources),
    /// The effective settings, after validation.
    VideoSettings(VideoSettings),
    /// What validation changed, after the [`CoreEvent::VideoSettings`] that
    /// holds the result. Not sent when nothing changed.
    VideoSettingsAdjusted(Vec<VideoAdjustment>),
    /// What our video is really sent as, when the encoder cannot do what the
    /// settings ask. Not sent when it is as asked.
    VideoSending {
        kind: VideoKind,
        changes: Vec<VideoAdjustment>,
    },
    /// The whole list, ours included.
    VideoTracks {
        room_id: RoomId,
        tracks: Vec<VideoTrackView>,
    },
    /// Sent once per track listed in `VideoTracks`; the feed ends when the
    /// track does.
    VideoFeed {
        track: VideoTrackId,
        feed: VideoFeed,
    },
    CameraPreview(VideoFeed),
    LocalVideo(LocalVideo),
    /// Answers [`Command::ProbeVideoEncoders`]; also sent when the one in use
    /// changes.
    VideoEncoders(VideoEncoders),
    /// About 1 Hz during a call with video.
    VideoStats(VideoStats),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_summary_new_has_zero_defaults() {
        let r = RoomSummary::new(RoomId::from("!r:x"), "Lounge".into());
        assert_eq!(r.id, RoomId::from("!r:x"));
        assert_eq!(r.name, "Lounge");
        assert_eq!(
            (r.unread_messages, r.unread_mentions, r.unread_notifications),
            (0, 0, 0)
        );
        assert_eq!(r.highlights, 0);
        assert!(!r.is_dm && !r.is_space && !r.is_invite && !r.marked_unread);
        assert!(r.avatar.is_none() && r.last_message.is_none());
    }

    #[test]
    fn room_list_query_defaults() {
        let q = RoomListQuery::default();
        assert_eq!(q.tab, RoomListTab::All);
        assert_eq!(RoomListTab::default(), RoomListTab::All);
        assert!(q.search.is_empty());
    }

    fn preview() -> MessagePreview {
        MessagePreview {
            sender: UserId::from("@a:x"),
            sender_name: Some("Ann".into()),
            body: "secret-body-x".into(),
            timestamp_ms: 4242,
            is_own: false,
        }
    }

    #[test]
    fn message_preview_debug_hides_body() {
        let dbg = format!("{:?}", preview());
        assert!(!dbg.contains("secret-body-x"), "{dbg}");
        assert!(dbg.contains("@a:x"), "{dbg}");
        assert!(dbg.contains("4242"), "{dbg}");
    }

    #[test]
    fn room_summary_debug_hides_preview_body() {
        let mut room = RoomSummary::new(RoomId::from("!r:x"), "Lounge".into());
        room.last_message = Some(preview());
        let dbg = format!("{room:?}");
        assert!(!dbg.contains("secret-body-x"), "{dbg}");
        assert!(dbg.contains("Lounge"), "{dbg}");
        let ev = CoreEvent::RoomListChanged(vec![ListDiff::Reset { values: vec![room] }]);
        assert!(!format!("{ev:?}").contains("secret-body-x"));
    }

    #[test]
    fn avatar_image_debug_shows_length_only() {
        let img = AvatarImage::from(vec![0xAB; 3]);
        let dbg = format!("{img:?}");
        assert!(dbg.contains('3'), "{dbg}");
        assert!(
            !dbg.to_lowercase().contains("ab") && !dbg.contains("171"),
            "{dbg}"
        );
        assert_eq!(img.as_bytes(), &[0xAB; 3]);
        let ev = CoreEvent::Avatar {
            id: AvatarId::from("mxc://x/y"),
            image: Some(img),
        };
        assert!(format!("{ev:?}").contains("mxc://x/y"));
    }

    #[test]
    fn active_call_debug_shows_user_ids_but_not_names() {
        let ev = CoreEvent::ActiveCall {
            room_id: RoomId::from("!r:x"),
            participants: 1,
            members: vec![CallMemberView {
                user_id: UserId::from("@bob:x"),
                display_name: Some("Secret Bob".into()),
                avatar: None,
            }],
        };
        let dbg = format!("{ev:?}");
        assert!(dbg.contains("@bob:x"), "{dbg}");
        assert!(!dbg.contains("Secret"), "{dbg}");
    }

    #[test]
    fn password_debug_is_redacted() {
        let dbg = format!("{:?}", Password::from("hunter2-x"));
        assert!(!dbg.contains("hunter2-x"), "{dbg}");
    }

    #[test]
    fn message_item_debug_hides_body() {
        let item = TimelineItem::new(
            "i".into(),
            TimelineItemKind::Message {
                sender: UserId::from("@a:x"),
                body: "secret-body-x".into(),
                is_own: false,
                timestamp_ms: 1,
                sent: SendStatus::Sent,
                details: Box::default(),
            },
        );
        assert!(!format!("{item:?}").contains("secret-body-x"));
        let ev = CoreEvent::TimelineDiff {
            room_id: RoomId::from("!r:x"),
            diffs: vec![ListDiff::Reset { values: vec![item] }],
        };
        assert!(!format!("{ev:?}").contains("secret-body-x"));
    }

    #[test]
    fn send_message_debug_hides_text() {
        let cmd = Command::SendMessage {
            text: MessageText::from("secret-body-x"),
        };
        let dbg = format!("{cmd:?}");
        assert!(!dbg.contains("secret-body-x"), "{dbg}");
    }

    #[test]
    fn oauth_url_debug_hides_query() {
        let ev = CoreEvent::OAuthUrl(AuthUrl::from(
            "https://auth.example.org/authorize?state=secret-state-x&code_challenge=c",
        ));
        let dbg = format!("{ev:?}");
        assert!(!dbg.contains("secret-state-x"), "{dbg}");
        assert!(!dbg.contains("code_challenge"), "{dbg}");
        assert!(dbg.contains("auth.example.org"), "{dbg}");
    }

    #[test]
    fn new_item_has_no_readers_and_default_details_are_empty() {
        let item = TimelineItem::new("i".into(), TimelineItemKind::ReadMarker);
        assert_eq!(item.id, "i");
        assert!(item.read_by.is_empty());
        let d = MessageDetails::default();
        assert!(d.content.blocks.is_empty());
        assert_eq!(d.kind, MessageKind::Text);
        assert!(!d.sender_name_ambiguous && !d.edited && !d.highlighted);
        assert!(d.sender_name.is_none() && d.reply_to.is_none() && d.send_failure.is_none());
        assert!(d.reactions.is_empty());
        assert_eq!(d.actions, ItemActions::default());
        let a = d.actions;
        assert!(!a.can_reply && !a.can_edit && !a.can_redact && !a.can_react && !a.can_copy);
    }

    const SENTINELS: [&str; 4] = [
        "secret-body-x",
        "secret-key-x",
        "secret-url-x",
        "secret-reason-x",
    ];

    fn assert_clean(dbg: &str) {
        for s in SENTINELS {
            assert!(!dbg.contains(s), "{s} leaked in {dbg}");
        }
    }

    fn rich() -> RichText {
        RichText {
            blocks: vec![
                Block::Paragraph(vec![
                    Inline::Text {
                        text: "secret-body-x".into(),
                        style: TextStyle::default(),
                    },
                    Inline::Link {
                        text: "secret-body-x".into(),
                        url: "https://secret-url-x".into(),
                        style: TextStyle::default(),
                    },
                    Inline::Mention {
                        target: MentionTarget::User(UserId::from("@a:x")),
                        label: "secret-body-x".into(),
                    },
                    Inline::Spoiler(vec![Inline::Text {
                        text: "secret-body-x".into(),
                        style: TextStyle::default(),
                    }]),
                ]),
                Block::Code {
                    text: "secret-body-x".into(),
                },
                Block::Quote(vec![Block::Heading {
                    level: 1,
                    inlines: vec![Inline::LineBreak],
                }]),
            ],
        }
    }

    fn preview_reply() -> ReplyPreview {
        ReplyPreview {
            event_id: EventId::from("$e"),
            sender: UserId::from("@a:x"),
            sender_name: Some("Ann".into()),
            body: "secret-body-x".into(),
            state: ReplyState::Ready,
        }
    }

    fn reaction() -> ReactionGroup {
        ReactionGroup {
            key: "secret-key-x".into(),
            count: 2,
            own: true,
            senders: vec![UserId::from("@a:x")],
        }
    }

    fn outgoing() -> OutgoingMessage {
        OutgoingMessage {
            room_id: RoomId::from("!r:x"),
            text: MessageText::from("secret-body-x"),
            mentions: vec![MentionRef {
                label: "secret-body-x".into(),
                user_id: UserId::from("@a:x"),
            }],
            reply_to: Some("item-1".into()),
            kind: MessageKind::Text,
            format: TextFormat::Markdown,
            thread_root: None,
        }
    }

    fn rich_item() -> TimelineItem {
        let details = MessageDetails {
            content: rich(),
            reply_to: Some(preview_reply()),
            reactions: vec![reaction()],
            ..MessageDetails::default()
        };
        TimelineItem::new(
            "i".into(),
            TimelineItemKind::Message {
                sender: UserId::from("@a:x"),
                body: "secret-body-x".into(),
                is_own: false,
                timestamp_ms: 7,
                sent: SendStatus::Sent,
                details: Box::new(details),
            },
        )
    }

    #[test]
    fn rich_text_debug_shows_counts_only() {
        let dbg = format!("{:?}", rich());
        assert_clean(&dbg);
        assert_eq!(dbg, "RichText(<4 blocks, 6 inlines>)");
        for block in &rich().blocks {
            assert_clean(&format!("{block:?}"));
        }
    }

    #[test]
    fn rich_message_item_debug_is_clean() {
        let item = rich_item();
        assert_clean(&format!("{item:?}"));
        let ev = CoreEvent::TimelineDiff {
            room_id: RoomId::from("!r:x"),
            diffs: vec![
                ListDiff::Reset {
                    values: vec![item.clone()],
                },
                ListDiff::PushBack { value: item },
            ],
        };
        assert_clean(&format!("{ev:?}"));
    }

    #[test]
    fn reply_reaction_and_outgoing_debug_are_clean() {
        let dbg = format!("{:?}", preview_reply());
        assert_clean(&dbg);
        assert!(dbg.contains("@a:x"), "{dbg}");
        let dbg = format!("{:?}", reaction());
        assert_clean(&dbg);
        assert!(dbg.contains('2'), "{dbg}");
        assert_clean(&format!("{:?}", outgoing()));
        assert_clean(&format!(
            "{:?}",
            MentionRef {
                label: "secret-body-x".into(),
                user_id: UserId::from("@a:x")
            }
        ));
    }

    #[test]
    fn members_event_debug_hides_the_query() {
        let ev = CoreEvent::Members {
            room_id: RoomId::from("!r:x"),
            query: MessageText::from("secret-body-x"),
            members: vec![Member {
                user_id: UserId::from("@a:x"),
                display_name: None,
            }],
        };
        let dbg = format!("{ev:?}");
        assert_clean(&dbg);
        assert!(dbg.contains("@a:x") && dbg.contains("!r:x"), "{dbg}");
    }

    #[test]
    fn new_commands_debug_is_clean() {
        let cmds = [
            Command::Send(outgoing()),
            Command::Edit {
                item_id: "i".into(),
                message: outgoing(),
            },
            Command::Redact {
                room_id: RoomId::from("!r:x"),
                item_id: "i".into(),
                reason: Some(MessageText::from("secret-reason-x")),
            },
            Command::ToggleReaction {
                room_id: RoomId::from("!r:x"),
                item_id: "i".into(),
                key: "secret-key-x".into(),
            },
            Command::SearchMembers {
                room_id: RoomId::from("!r:x"),
                query: "secret-body-x".into(),
            },
        ];
        for cmd in cmds {
            assert_clean(&format!("{cmd:?}"));
        }
        let dbg = format!(
            "{:?}",
            Command::Redact {
                room_id: RoomId::from("!r:x"),
                item_id: "item-9".into(),
                reason: None,
            }
        );
        assert!(dbg.contains("item-9") && dbg.contains("!r:x"), "{dbg}");
    }

    #[test]
    fn plain_new_commands_are_constructible() {
        let r = RoomId::from("!r:x");
        let cmds = [
            Command::RetrySend {
                room_id: r.clone(),
                item_id: "i".into(),
            },
            Command::DiscardSend {
                room_id: r.clone(),
                item_id: "i".into(),
            },
            Command::PaginateBackwards { room_id: r.clone() },
            Command::MarkRead {
                room_id: r.clone(),
                fully_read: true,
            },
            Command::MoveReadMarker { room_id: r.clone() },
            Command::SetTyping {
                room_id: r,
                typing: false,
            },
        ];
        assert_eq!(cmds.len(), 6);
    }

    #[test]
    fn new_events_are_constructible_and_comparable() {
        let r = RoomId::from("!r:x");
        let _ = CoreEvent::Pagination {
            room_id: r.clone(),
            state: PaginationState::Loading,
        };
        let _ = CoreEvent::Typing {
            room_id: r.clone(),
            users: vec![TypingUser {
                user_id: UserId::from("@a:x"),
                name: None,
            }],
        };
        let _ = CoreEvent::Members {
            room_id: r.clone(),
            query: MessageText::from(""),
            members: vec![Member {
                user_id: UserId::from("@a:x"),
                display_name: None,
            }],
        };
        let _ = CoreEvent::ActionFailed {
            room_id: r,
            action: ActionKind::Send,
            error: CoreError::ItemNotFound,
        };
        assert_ne!(CoreError::ItemNotFound, CoreError::NotAllowed);
        assert_ne!(PaginationState::Idle, PaginationState::ReachedStart);
        assert_eq!(
            TimelineItemKind::DateDivider { timestamp_ms: 1 },
            TimelineItemKind::DateDivider { timestamp_ms: 1 }
        );
    }

    const FILE_SENTINEL: &str = "secret-name-x.png";

    fn assert_no_phase5_secret(dbg: &str) {
        for s in [
            FILE_SENTINEL,
            "secret-body-x",
            "secret-name-x",
            "secret-key-x",
        ] {
            assert!(!dbg.contains(s), "{s} leaked in {dbg}");
        }
    }

    fn media_content() -> MediaContent {
        MediaContent::new(MediaKind::Image, FILE_SENTINEL.into())
    }

    fn attachment() -> OutgoingAttachment {
        OutgoingAttachment {
            room_id: RoomId::from("!r:x"),
            filename: FILE_SENTINEL.into(),
            mimetype: "image/png".into(),
            data: AttachmentData::Path(PathBuf::from("/home/secret-name-x/pic.png")),
            kind: MediaKind::Image,
            width: Some(2),
            height: Some(3),
            thumbnail: Some(UploadThumbnail {
                data: MediaBytes::from(b"secret-body-x".to_vec()),
                mimetype: "image/jpeg".into(),
                width: 1,
                height: 1,
            }),
            reply_to: None,
            thread_root: None,
        }
    }

    #[test]
    fn media_bytes_compare_by_content_and_debug_shows_the_length() {
        let a = MediaBytes::from(b"secret-body-x".to_vec());
        assert_eq!(a, MediaBytes::from(b"secret-body-x".to_vec()));
        assert_ne!(a, MediaBytes::from(vec![1]));
        assert_eq!(a.clone().as_bytes(), a.as_bytes());
        let dbg = format!("{a:?}");
        assert_eq!(dbg, "MediaBytes(<13 bytes>)");
        let ev = CoreEvent::Media {
            room_id: RoomId::from("!r:x"),
            item_id: "i".into(),
            size: MediaSize::Full,
            result: Ok(a),
        };
        assert_no_phase5_secret(&format!("{ev:?}"));
    }

    #[test]
    fn media_attachment_and_command_debug_hide_names_paths_and_bytes() {
        let dbg = format!("{:?}", media_content());
        assert_no_phase5_secret(&dbg);
        assert!(dbg.contains("Image"), "{dbg}");
        let details = MessageDetails {
            media: Some(Box::new(media_content())),
            ..MessageDetails::default()
        };
        let item = TimelineItem::new(
            "i".into(),
            TimelineItemKind::Message {
                sender: UserId::from("@a:x"),
                body: FILE_SENTINEL.into(),
                is_own: false,
                timestamp_ms: 1,
                sent: SendStatus::Sent,
                details: Box::new(details),
            },
        );
        assert_no_phase5_secret(&format!("{item:?}"));
        assert_no_phase5_secret(&format!("{:?}", attachment()));
        assert_no_phase5_secret(&format!("{:?}", Command::SendAttachment(attachment())));
        let save = Command::SaveMedia {
            room_id: RoomId::from("!r:x"),
            item_id: "i".into(),
            path: PathBuf::from("/home/secret-name-x/secret-name-x.png"),
        };
        let dbg = format!("{save:?}");
        assert_no_phase5_secret(&dbg);
        assert!(dbg.contains("!r:x"), "{dbg}");
    }

    #[test]
    fn notification_keyword_and_profile_debug_are_clean() {
        let view = NotificationView {
            room_id: RoomId::from("!r:x"),
            event_id: EventId::from("$e"),
            room_name: "secret-name-x".into(),
            sender: UserId::from("@a:x"),
            sender_name: Some("secret-name-x".into()),
            is_dm: false,
            kind: NotificationKind::Mention,
            preview: Some(MessageText::from("secret-body-x")),
        };
        let dbg = format!("{view:?}");
        assert_no_phase5_secret(&dbg);
        assert!(dbg.contains("@a:x") && dbg.contains("Mention"), "{dbg}");
        assert_no_phase5_secret(&format!("{:?}", CoreEvent::Notification(view)));
        let settings = NotificationSettingsView {
            group_default: RoomNotificationModeView::AllMessages,
            dm_default: RoomNotificationModeView::Mute,
            keywords: vec!["secret-name-x".into()],
        };
        assert_no_phase5_secret(&format!("{:?}", CoreEvent::NotificationSettings(settings)));
        for cmd in [
            Command::AddKeyword {
                keyword: "secret-name-x".into(),
            },
            Command::RemoveKeyword {
                keyword: "secret-name-x".into(),
            },
            Command::SetDisplayName {
                name: "secret-name-x".into(),
            },
            Command::SetAvatar {
                data: MediaBytes::from(b"secret-body-x".to_vec()),
                mimetype: "image/png".into(),
            },
            Command::SetRoomName {
                room_id: RoomId::from("!r:x"),
                name: "secret-name-x".into(),
            },
            Command::SetRoomTopic {
                room_id: RoomId::from("!r:x"),
                topic: Some("secret-name-x".into()),
            },
            Command::JoinRoom {
                target: "#secret-name-x:localhost".into(),
                via: Vec::new(),
            },
            Command::CreateRoom(CreateRoomRequest {
                name: "secret-name-x".into(),
                topic: Some("secret-name-x".into()),
                encrypted: true,
                visibility: RoomVisibility::Public {
                    alias: "secret-name-x".into(),
                },
                invitees: Vec::new(),
            }),
        ] {
            assert_no_phase5_secret(&format!("{cmd:?}"));
        }
        let events = [
            CoreEvent::OwnProfile(OwnProfileView {
                display_name: Some("secret-name-x".into()),
                avatar: None,
            }),
            CoreEvent::RoomDetails(RoomDetailsView {
                room_id: RoomId::from("!r:x"),
                name: "secret-name-x".into(),
                topic: Some("secret-name-x".into()),
                avatar: None,
                is_encrypted: true,
                alias: Some("secret-name-x".into()),
                permissions: RoomPermissions::default(),
            }),
            CoreEvent::RoomMembers {
                room_id: RoomId::from("!r:x"),
                members: vec![RoomMemberView {
                    user_id: UserId::from("@a:x"),
                    display_name: Some("secret-name-x".into()),
                    avatar: None,
                    power: PowerLevelView::Level(50),
                    role: Role::Moderator,
                    membership: MembershipView::Joined,
                }],
                truncated: false,
            },
            CoreEvent::Spaces(vec![SpaceView {
                id: RoomId::from("!s:x"),
                name: "secret-name-x".into(),
                avatar: None,
                level: 0,
                children: 3,
                rooms: Vec::new(),
            }]),
        ];
        for ev in events {
            assert_no_phase5_secret(&format!("{ev:?}"));
        }
        let thread = ThreadSummaryView {
            replies: 2,
            latest_sender: Some(UserId::from("@a:x")),
            latest_sender_name: Some("secret-name-x".into()),
            latest_preview: Some("secret-body-x".into()),
        };
        let details = MessageDetails {
            thread: Some(thread),
            ..MessageDetails::default()
        };
        assert_no_phase5_secret(&format!("{details:?}"));
        assert_no_phase5_secret(&format!("{:?}", UiSettings::default()));
    }

    #[test]
    fn existing_constructors_give_phase5_fields_their_defaults() {
        let r = RoomSummary::new(RoomId::from("!r:x"), "Lounge".into());
        assert!(r.notification_mode.is_none());
        assert!(RoomListQuery::default().space.is_none());
        let d = MessageDetails::default();
        assert!(d.media.is_none() && d.thread.is_none());
        assert!(outgoing().thread_root.is_none());
        let s = UiSettings::default();
        assert_eq!(s.theme, ThemeChoice::System);
        assert!(s.desktop_notifications && s.show_message_content && s.tray_badge);
        assert_eq!(
            MediaContent::new(MediaKind::File, "f".into()),
            MediaContent::new(MediaKind::File, "f".into())
        );
    }

    #[test]
    fn login_command_debug_hides_password() {
        let cmd = Command::LoginPassword {
            username: "alice".into(),
            password: Password::from("hunter2-x"),
            server: None,
        };
        let dbg = format!("{cmd:?}");
        assert!(!dbg.contains("hunter2-x"), "{dbg}");
        assert!(dbg.contains("alice"));
    }

    #[test]
    fn set_room_tag_debug_follows_the_notification_mode() {
        let cmd = Command::SetRoomTag {
            room_id: RoomId::from("!r:x"),
            tag: Some(RoomTagView::Favourite),
        };
        let dbg = format!("{cmd:?}");
        assert!(dbg.starts_with("SetRoomTag"), "{dbg}");
        assert!(dbg.contains("!r:x") && dbg.contains("Favourite"), "{dbg}");
        let none = format!(
            "{:?}",
            Command::SetRoomTag {
                room_id: RoomId::from("!r:x"),
                tag: None,
            }
        );
        assert!(none.contains("None"), "{none}");
    }

    #[test]
    fn a_new_summary_has_no_tags() {
        let r = RoomSummary::new(RoomId::from("!r:x"), "Lounge".into());
        assert!(!r.is_favourite && !r.is_low_priority);
    }
}

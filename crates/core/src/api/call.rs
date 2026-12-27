//! Call types of the core API: the call's state and who is in it.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::rooms::hide_opt;
use super::types::{AvatarId, DeviceId, RoomId, UserId, string_newtype};

string_newtype!(
    /// A user's device in a call. Opaque; stable for the length of that
    /// device's membership.
    ParticipantId
);
/// MatrixRTC's `m.call.intent`, shown by rings and call lists. It does not
/// decide what is sent: cameras and shares have their own commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallIntent {
    #[default]
    Audio,
    Video,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum SoundSource {
    #[default]
    Voice,
    ScreenShare,
}

impl CallIntent {
    /// matrix-js-sdk's spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Video => "video",
        }
    }

    /// Anything but `video` is a voice call.
    pub fn from_intent(value: Option<&str>) -> Self {
        match value {
            Some("video") => Self::Video,
            _ => Self::Audio,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallState {
    Idle,
    /// Getting the SFU token, connecting, publishing.
    Joining {
        room_id: RoomId,
    },
    Connected {
        room_id: RoomId,
        /// Media is end-to-end encrypted; follows the room, as Element Call
        /// does.
        encrypted: bool,
    },
    Reconnecting {
        room_id: RoomId,
        /// Consecutive failed attempts so far.
        attempt: u32,
    },
    Left {
        room_id: RoomId,
        reason: CallEndReason,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallEndReason {
    Hangup,
    /// Joining or reconnecting failed for good. The text holds no secret.
    Failed(String),
}

/// One device in the current call.
#[derive(Clone, Debug, PartialEq)]
pub struct Participant {
    pub id: ParticipantId,
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub display_name: Option<String>,
    pub is_local: bool,
    /// Muted by them, or not publishing.
    pub muted: bool,
    /// From the SFU or local voice activity.
    pub speaking: bool,
    /// Local playback volume of their voice; 100 is unchanged.
    pub volume_percent: u16,
    /// Local playback volume of their screen shares; 100 is unchanged.
    pub share_volume_percent: u16,
    pub cleaning: CleaningStatus,
}

/// How many people [`CoreEvent::ActiveCall`](super::CoreEvent::ActiveCall)
/// lists for one room's call.
pub const MAX_CALL_MEMBERS: usize = 25;

/// One person in a room's call: listed once, however many devices they have in
/// it. `Debug` hides the display name.
#[derive(Clone, PartialEq, Eq)]
pub struct CallMemberView {
    pub user_id: UserId,
    /// Cleaned to one line.
    pub display_name: Option<String>,
    pub avatar: Option<AvatarId>,
}

impl fmt::Debug for CallMemberView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallMemberView")
            .field("user_id", &self.user_id)
            .field("display_name", &hide_opt(&self.display_name))
            .field("avatar", &self.avatar)
            .finish()
    }
}

/// Whether this device cleans a participant's voice with DeepFilterNet3.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CleaningStatus {
    /// Cleaning other voices is off, or this is you.
    #[default]
    Off,
    /// The model loads once per call.
    Starting,
    /// Played about 30 ms later than it would be otherwise.
    Cleaned,
    Skipped(SkipReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// The per-person setting is
    /// [`VoiceCleaning::Never`](super::VoiceCleaning::Never).
    Never,
    /// More people talk than
    /// [`limits::CLEANED_VOICES`](super::limits::CLEANED_VOICES) (voices set to
    /// always come first, then the loudest), or are in the call than
    /// [`limits::CLEANING_FILTERS`](super::limits::CLEANING_FILTERS) (the
    /// earliest to join keep theirs).
    Limit,
    /// DeepFilterNet's model is not installed, or the filter failed.
    Unavailable,
    /// Their device says it cleans their voice already
    /// ([`RemoteCleaning::skip_cleaned`](super::RemoteCleaning::skip_cleaned));
    /// [`VoiceCleaning::Always`](super::VoiceCleaning::Always) cleans it here
    /// too.
    AlreadyClean,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_member_debug_hides_the_name_but_not_the_user() {
        let m = CallMemberView {
            user_id: UserId::from("@bob:x"),
            display_name: Some("Secret Bob".into()),
            avatar: None,
        };
        let text = format!("{m:?}");
        assert!(text.contains("@bob:x"), "{text}");
        assert!(!text.contains("Secret"), "{text}");
    }

    #[test]
    fn intents_use_matrix_js_sdk_spelling() {
        assert_eq!(CallIntent::Audio.as_str(), "audio");
        assert_eq!(CallIntent::Video.as_str(), "video");
        assert_eq!(CallIntent::from_intent(Some("video")), CallIntent::Video);
        for other in [None, Some("audio"), Some("Video"), Some("")] {
            assert_eq!(
                CallIntent::from_intent(other),
                CallIntent::Audio,
                "{other:?}"
            );
        }
        assert_eq!(
            serde_json::to_string(&CallIntent::Video).unwrap(),
            "\"video\""
        );
    }
}

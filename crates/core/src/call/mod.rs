//! MatrixRTC calls: signalling here, media in `media`.
//!
//! Joining follows Element Call's compatibility mode (see `membership`). The
//! delayed leave is scheduled before our membership is published, so a crash at
//! any later point still removes it; the SFU comes last. Leaving fires the
//! delayed leave at once, or sends the empty membership.

mod capture;
mod cleaning;
mod cue;
mod e2ee;
mod encoder;
mod jwt;
mod media;
mod media_thread;
pub(crate) mod membership;
mod own_membership;
mod participants;
pub(crate) mod ringing;
mod sfus;
mod video;
pub(crate) mod watcher;

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use livekit::e2ee::key_provider::KeyProvider;
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::id::ParticipantIdentity;
use matrix_sdk::deserialized_responses::EncryptionInfo;
use matrix_sdk::event_handler::EventHandlerHandle;
use matrix_sdk::ruma::api::client::rtc::RtcTransport;
use matrix_sdk::ruma::events::AnyToDeviceEvent;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::{Client, Room, RoomState};
use tokio::sync::{Mutex, Notify, mpsc, watch};
use tokio::task::JoinHandle;

#[cfg(target_os = "linux")]
pub(crate) use self::capture::{Capture, CaptureSink, PreviewSink, PusherSlot, next_serial};
pub(crate) use self::capture::{CaptureEnded, CaptureSerial, Captured};
use self::cleaning::Cleaning;
pub(crate) use self::cleaning::announcement;
pub(crate) use self::cue::{CueHandle, queue as queue_cue};
use self::e2ee::KeyPlanner;
pub(crate) use self::e2ee::SECRET_LOG_TARGETS;
pub(crate) use self::encoder::{Available as VideoEncodersAvailable, Sending, tuned};
use self::media::{ConnectionShared, Publish, SfuConnection, SharedFlags};
pub(crate) use self::media::{MediaNotice, VideoSource};
use self::membership::MEMBERSHIP_EXPIRES;
use self::own_membership::{
    OwnMembership, REJOIN_GIVE_UP, keep_membership, schedule_delayed_leave, send_membership,
};
pub(crate) use self::participants::active_memberships;
use self::participants::{Ours, watch_participants};
use self::sfus::{Expected, Remotes, SfuManager, manage_sfus};
use self::video::Videos;
use crate::api::{
    AudioSettings, CallIntent, CallSounds, CoreError, CoreEvent, EncoderBackend, LocalVideo,
    RemoteCleaning, RoomId, SoundSource, UserId, VideoKind, VideoQuality, VideoTrackId,
    VoiceCleaning,
};

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Per-user playback volumes, shared with the engine so participants carry the
/// current values.
pub(crate) type UserVolumes = Arc<RwLock<BTreeMap<(SoundSource, UserId), u16>>>;

pub(crate) fn volumes_of(settings: &AudioSettings) -> BTreeMap<(SoundSource, UserId), u16> {
    [SoundSource::Voice, SoundSource::ScreenShare]
        .into_iter()
        .flat_map(|source| {
            settings
                .volumes_of(source)
                .iter()
                .map(move |(user, percent)| ((source, user.clone()), *percent))
        })
        .collect()
}

/// Percent (100 when not set).
pub(crate) fn user_volume(volumes: &UserVolumes, user: &UserId, source: SoundSource) -> u16 {
    volumes
        .read()
        .ok()
        .and_then(|v| v.get(&(source, user.clone())).copied())
        .unwrap_or(100)
}

pub(crate) struct CallSession {
    pub room_id: RoomId,
    room: Room,
    state_key: String,
    delay_id: Arc<Mutex<Option<String>>>,
    /// Our SFU, where we publish.
    own: Option<SfuConnection>,
    remotes: Remotes,
    flags: SharedFlags,
    cleaning: Cleaning,
    videos: Videos,
    /// What our SFU connection announces about our microphone's cleaning.
    announce: watch::Sender<Option<&'static str>>,
    /// The live call-sound settings, read by the call's [`CueHandle`].
    sounds: watch::Sender<CallSounds>,
    own_identity: String,
    /// Media is end-to-end encrypted (the room is).
    pub encrypted: bool,
    /// Receives the other members' call keys, in an encrypted room.
    key_handler: Option<EventHandlerHandle>,
    /// The notification we sent as the first member, to tell its declines.
    pub notification: Option<String>,
    pub notices: mpsc::Receiver<MediaNotice>,
    tasks: Vec<JoinHandle<()>>,
}

pub(crate) struct CallAudio {
    pub voice: Option<crate::audio_session::Voice>,
    pub sounds: CallSounds,
    pub outgoing: Option<twicecat_audio::Outgoing>,
    pub bitrate_kbps: u16,
    pub cleaning: (RemoteCleaning, BTreeMap<UserId, VoiceCleaning>),
    /// What we announce about our microphone's cleaning ([`announcement`]).
    pub announce: Option<&'static str>,
    /// Where other voices are cleaned, for the audio stats.
    pub cleaning_backend: Option<crate::audio_session::CleaningBackend>,
}

/// The longest one network step of joining or leaving a call may take. The SDK
/// retries server errors and rate limits for minutes, and the core handles no
/// other command (a message, push-to-talk, leaving) meanwhile.
pub(super) const CALL_STEP_LIMIT: Duration = Duration::from_secs(20);

async fn bounded<T>(
    what: &str,
    step: impl Future<Output = Result<T, CoreError>>,
) -> Result<T, CoreError> {
    tokio::time::timeout(CALL_STEP_LIMIT, step)
        .await
        .unwrap_or_else(|_| Err(CoreError::Call(format!("{what} took too long"))))
}

/// Rings a DM, quietly notifies elsewhere (as Element Call). Returns the
/// notification's event ID; a failure only means nobody is rung.
async fn send_notification(
    room: &Room,
    membership_event: &str,
    intent: CallIntent,
) -> Option<String> {
    let ring = room.is_direct().await.unwrap_or(false);
    let content = ringing::notification_content(membership_event, ring, now_ms(), intent);
    let sent = tokio::time::timeout(
        CALL_STEP_LIMIT,
        room.send_raw(ringing::NOTIFICATION_EVENT, content),
    )
    .await;
    match sent {
        Ok(Ok(sent)) => Some(sent.response.event_id.to_string()),
        Ok(Err(_)) | Err(_) => {
            tracing::warn!("could not send the call notification");
            None
        }
    }
}

/// Our LiveKit service URL: `service_override`, or our homeserver's (MSC4143
/// discovery, then `.well-known` `rtc_foci`, as the SDK does).
async fn own_livekit_service(
    client: &Client,
    service_override: Option<&str>,
) -> Result<String, CoreError> {
    if let Some(url) = service_override {
        return Ok(url.to_owned());
    }
    let transports = client
        .discover_rtc_transports()
        .await
        .map_err(|_| CoreError::Call("could not discover the call service".into()))?
        .unwrap_or_default();
    transports
        .into_iter()
        .find_map(|t| match t {
            // The service URL is optional; a transport without one (the `url`
            // form) cannot mint a token, so it is skipped.
            #[allow(deprecated)] // `service_url` is the field we still need.
            RtcTransport::LiveKit(lk) => lk.service_url,
            #[allow(deprecated)] // the pre-MSC4195-final `livekit` type.
            RtcTransport::LegacyLiveKit(lk) => lk.service_url,
            _ => None,
        })
        .ok_or_else(|| CoreError::Call("this homeserver offers no call service".into()))
}

async fn is_encrypted(room: &Room) -> Result<bool, CoreError> {
    bounded("checking the room's encryption", async {
        room.latest_encryption_state()
            .await
            .map(|state| state.is_encrypted())
            .map_err(|_| CoreError::Call("could not check whether the room is encrypted".into()))
    })
    .await
}

/// Our first media key, already set, and the plan for the next ones.
fn own_keys(own_identity: &str) -> (KeyProvider, KeyPlanner) {
    let provider = KeyProvider::new(e2ee::key_provider_options());
    let first = e2ee::random_key();
    provider.set_key(
        &ParticipantIdentity(own_identity.to_owned()),
        0,
        first.to_vec(),
    );
    (provider, KeyPlanner::new(first, Instant::now()))
}

/// Gives the others' media keys to `provider` as they arrive.
fn receive_keys(client: &Client, room_id: &RoomId, provider: &KeyProvider) -> EventHandlerHandle {
    let provider = provider.clone();
    let room_id = room_id.as_str().to_owned();
    client.add_event_handler(
        move |event: Raw<AnyToDeviceEvent>, info: Option<EncryptionInfo>| {
            let provider = provider.clone();
            let room_id = room_id.clone();
            async move { e2ee::receive_key(&event, info.as_ref(), &room_id, &provider) }
        },
    )
}

/// Where we join, and as whom.
struct Place {
    room: Room,
    user_id: String,
    device_id: String,
    /// Of our membership event.
    state_key: String,
    /// What the SFU and the other members know us by.
    identity: String,
    service_url: String,
    encrypted: bool,
}

impl Place {
    async fn find(
        client: &Client,
        room_id: &RoomId,
        service_override: Option<&str>,
    ) -> Result<Self, CoreError> {
        let sdk_id = crate::timeline::parse_room_id(room_id)?;
        let room = client
            .get_room(&sdk_id)
            .filter(|r| r.state() == RoomState::Joined)
            .ok_or_else(|| CoreError::UnknownRoom(room_id.clone()))?;
        let user_id = client.user_id().ok_or(CoreError::NotLoggedIn)?.to_string();
        let device_id = client
            .device_id()
            .ok_or(CoreError::NotLoggedIn)?
            .to_string();
        let service_url = bounded(
            "finding the call service",
            own_livekit_service(client, service_override),
        )
        .await?;
        let encrypted = is_encrypted(&room).await?;
        let version = room
            .version()
            .map_or_else(|| "1".to_owned(), |v| v.as_str().to_owned());
        Ok(Self {
            state_key: membership::state_key(&user_id, &device_id, &version),
            identity: membership::member_id(&user_id, &device_id),
            room,
            user_id,
            device_id,
            service_url,
            encrypted,
        })
    }
}

/// What the connection to our own SFU starts with.
struct OwnConnection {
    service_url: String,
    publish: Publish,
    expected: watch::Receiver<BTreeSet<String>>,
}

impl CallSession {
    /// Publishes on `service_override`, or our homeserver's call service. On
    /// failure nothing stays published.
    pub(crate) async fn join(
        client: &Client,
        room_id: RoomId,
        intent: CallIntent,
        audio: CallAudio,
        events: mpsc::Sender<CoreEvent>,
        volumes: UserVolumes,
        service_override: Option<&str>,
    ) -> Result<Self, CoreError> {
        let Place {
            room,
            user_id,
            device_id,
            state_key,
            identity: own_identity,
            service_url,
            encrypted,
        } = Place::find(client, &room_id, service_override).await?;
        // A delayed leave that timed out here but reached the server only
        // clears a membership that was never sent.
        let delay_id = bounded(
            "preparing the call membership",
            schedule_delayed_leave(client, &room, &state_key),
        )
        .await?;
        let joined_ms = now_ms();
        let delay_id = Arc::new(Mutex::new(delay_id));
        let flags = SharedFlags::default();
        let (cleaning_settings, cleaning_choices) = audio.cleaning.clone();
        let cleaning = Cleaning::new(
            audio.voice.clone(),
            cleaning_settings,
            cleaning_choices,
            flags.clone(),
            audio.cleaning_backend.clone(),
        );
        let (announce, announce_rx) = watch::channel(audio.announce);
        let (sounds, sounds_rx) = watch::channel(audio.sounds);
        let cues = CueHandle::new(audio.voice.clone(), sounds_rx);
        let (to_engine, notices) = mpsc::channel(8);
        let (notices_all, from_connections) = mpsc::channel(16);
        let remotes: Remotes = Arc::default();
        let videos = Videos::new(&user_id, &device_id, Some(to_engine.clone()));
        let mut session = Self {
            room_id: room_id.clone(),
            room: room.clone(),
            state_key: state_key.clone(),
            delay_id: delay_id.clone(),
            own: None,
            remotes: remotes.clone(),
            flags: flags.clone(),
            cleaning: cleaning.clone(),
            videos: videos.clone(),
            announce,
            sounds,
            own_identity: own_identity.clone(),
            encrypted,
            key_handler: None,
            notification: None,
            notices,
            tasks: Vec::new(),
        };
        // Kept from now on: joining (the SFU above all) can take longer than
        // the delayed leave, and the server would send our leave meanwhile.
        let own_gone = Arc::new(Notify::new());
        let membership = OwnMembership {
            client: client.clone(),
            room: room.clone(),
            state_key: state_key.clone(),
            user_id,
            device_id,
            service_url: service_url.clone(),
            intent,
            delay_id,
            gone: own_gone.clone(),
            notices: to_engine.clone(),
            give_up_after: REJOIN_GIVE_UP,
        };
        let content = membership.content(None, MEMBERSHIP_EXPIRES);
        session
            .tasks
            .push(tokio::spawn(keep_membership(membership, joined_ms)));
        // Registered before anyone can see us join, so no key is missed.
        let keys = encrypted.then(|| own_keys(&own_identity));
        session.key_handler = keys
            .as_ref()
            .map(|(provider, _)| receive_keys(client, &room_id, provider));
        let shared = ConnectionShared {
            encryption: keys.as_ref().map(|(provider, _)| E2eeOptions {
                encryption_type: EncryptionType::Gcm,
                key_provider: provider.clone(),
            }),
            voice: audio.voice,
            volumes: volumes.clone(),
            flags: flags.clone(),
            cleaning: cleaning.clone(),
            videos: videos.clone(),
            notices: notices_all,
        };
        let (own_expected, own_expected_rx) = watch::channel(BTreeSet::new());
        let (key_index, key_index_rx) = watch::channel(0);
        let publish = Publish {
            outgoing: audio.outgoing,
            bitrate_kbps: audio.bitrate_kbps,
            key_index: encrypted.then_some(key_index_rx),
            announce: announce_rx,
        };
        let ours = OwnConnection {
            service_url: service_url.clone(),
            publish,
            expected: own_expected_rx,
        };
        if let Err(e) = session.enter(client, intent, content, ours, &shared).await {
            session.leave().await;
            return Err(e);
        }
        let (expected_tx, expected_rx) = watch::channel(Expected::new());
        let (recipients, recipients_rx) = watch::channel(Vec::new());
        if let Some((provider, planner)) = keys {
            session.tasks.push(tokio::spawn(e2ee::distribute_keys(
                client.clone(),
                room_id.as_str().to_owned(),
                own_identity.clone(),
                planner,
                provider,
                key_index,
                recipients_rx,
            )));
        }

        session.tasks.push(tokio::spawn(
            videos.clone().report(room_id.clone(), events.clone()),
        ));
        session.tasks.push(tokio::spawn(watch_participants(
            room,
            room_id.clone(),
            events,
            volumes,
            flags,
            videos,
            Ours {
                identity: own_identity,
                service: service_url.clone(),
                expected: expected_tx,
                recipients,
                gone: own_gone,
                cues,
            },
        )));
        session.tasks.push(tokio::spawn(manage_sfus(
            SfuManager {
                client: client.clone(),
                room_id: room_id.as_str().to_owned(),
                own_service: service_url,
                shared,
                remotes,
            },
            own_expected,
            expected_rx,
            from_connections,
            to_engine,
        )));
        Ok(session)
    }

    /// Shows us in the call, rings the others when we are the first, and
    /// connects to our own SFU. After an error the caller leaves.
    async fn enter(
        &mut self,
        client: &Client,
        intent: CallIntent,
        content: serde_json::Value,
        ours: OwnConnection,
        shared: &ConnectionShared,
    ) -> Result<(), CoreError> {
        // The first member rings the others (js-sdk `sendCallNotify`).
        let first = active_memberships(&self.room)
            .await
            .iter()
            .all(|m| m.backend_identity == self.own_identity);
        let membership_event = bounded(
            "sending the call membership",
            send_membership(&self.room, &self.state_key, content),
        )
        .await?;
        if first {
            self.notification = send_notification(&self.room, &membership_event, intent).await;
        }
        let sfu = jwt::sfu_access(client, &ours.service_url, self.room_id.as_str()).await?;
        let own = SfuConnection::connect(
            ours.service_url,
            &sfu,
            Some(ours.publish),
            ours.expected,
            shared,
        )
        .await?;
        self.own = Some(own);
        Ok(())
    }

    /// Held while our call membership is gone.
    pub(crate) fn set_held(&mut self, held: bool) {
        if let Some(own) = self.own.as_mut() {
            own.set_held(held);
        }
    }

    pub(crate) fn set_muted(&self, muted: bool) {
        if let Some(own) = &self.own {
            own.set_muted(muted);
        }
        if let Ok(mut f) = self.flags.flags.write() {
            if muted {
                f.muted.insert(self.own_identity.clone());
            } else {
                f.muted.remove(&self.own_identity);
            }
        }
        self.flags.changed.notify_one();
    }

    pub(crate) fn set_user_volume(&self, user: &UserId, source: SoundSource, percent: u16) {
        if let Some(own) = &self.own {
            own.set_user_volume(user, source, percent);
        }
        for remote in self.remotes.lock().expect("remotes lock").values() {
            remote.set_user_volume(user, source, percent);
        }
        self.flags.changed.notify_one();
    }

    pub(crate) fn set_cleaning(&self, settings: &AudioSettings) {
        self.cleaning
            .set_settings(settings.remote_cleaning, settings.user_cleaning.clone());
        self.announce.send_if_modified(|announced| {
            let now = announcement(settings);
            let changed = *announced != now;
            *announced = now;
            changed
        });
    }

    pub(crate) fn set_sounds(&self, sounds: &CallSounds) {
        self.sounds.send_if_modified(|current| {
            let changed = current != sounds;
            if changed {
                *current = *sounds;
            }
            changed
        });
    }

    /// Replaces the track of that kind we send.
    pub(crate) async fn start_video(
        &mut self,
        kind: VideoKind,
        quality: VideoQuality,
        sending: &Sending,
        source: VideoSource,
    ) -> Result<VideoTrackId, CoreError> {
        match self.own.as_mut() {
            Some(own) => own.start_video(kind, quality, sending, source).await,
            None => {
                if let VideoSource::Captured(c) = source {
                    c.capture.stop().await;
                }
                Err(CoreError::NotInCall)
            }
        }
    }

    /// Sends our track of `kind` again from the same source: the encoder in use
    /// was lost.
    pub(crate) async fn resend_video(
        &mut self,
        kind: VideoKind,
        quality: VideoQuality,
        sending: &Sending,
    ) -> Result<VideoTrackId, CoreError> {
        match self.own.as_mut() {
            Some(own) => own.resend_video(kind, quality, sending).await,
            None => Err(CoreError::NotInCall),
        }
    }

    pub(crate) fn capture_serial(&self, kind: VideoKind) -> Option<CaptureSerial> {
        self.own.as_ref().and_then(|own| own.capture_serial(kind))
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn start_share_sound(&mut self) -> Result<(), CoreError> {
        match self.own.as_mut() {
            Some(own) => own.start_share_sound().await,
            None => Err(CoreError::NotInCall),
        }
    }

    pub(crate) fn video_sending(&self, kind: VideoKind) -> Option<(VideoQuality, EncoderBackend)> {
        self.own.as_ref().and_then(|own| own.video_sending(kind))
    }

    pub(crate) async fn stop_video(&mut self, kind: VideoKind) {
        if let Some(own) = self.own.as_mut() {
            own.stop_video(kind).await;
        }
    }

    pub(crate) fn local_video(&self) -> LocalVideo {
        let sent = |kind| self.own.as_ref().and_then(|own| own.video_sent(kind));
        LocalVideo {
            camera: sent(VideoKind::Camera),
            screen: sent(VideoKind::Screen),
            screen_audio: self.own.as_ref().is_some_and(|own| own.share_sound_sent()),
        }
    }

    /// `false` when there is no such received track.
    pub(crate) fn set_video_view(
        &self,
        track: &VideoTrackId,
        width: u32,
        height: u32,
        visible: bool,
    ) -> bool {
        self.videos.set_view(track, width, height, visible)
    }

    /// Whether video tracks were reported, which leaving must clear.
    pub(crate) fn has_video(&self) -> bool {
        self.videos.any_shown()
    }

    /// The tasks stop first, so none of them publishes our membership again
    /// after it is removed.
    pub(crate) async fn leave(mut self) {
        if let Some(handle) = self.key_handler.take() {
            self.room.client().remove_event_handler(handle);
        }
        for task in self.tasks.drain(..) {
            task.abort();
            let _ = task.await;
        }
        if let Some(own) = self.own.take() {
            own.close().await;
        }
        let remotes: Vec<SfuConnection> = self
            .remotes
            .lock()
            .expect("remotes lock")
            .drain()
            .map(|(_, c)| c)
            .collect();
        for remote in remotes {
            remote.close().await;
        }
        let delay_id = self.delay_id.lock().await.take();
        own_membership::remove(&self.room, &self.state_key, delay_id).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_join_step_that_never_answers_fails_after_the_limit() {
        let started = tokio::time::Instant::now();
        let result: Result<(), CoreError> =
            bounded("sending the call membership", std::future::pending()).await;
        assert_eq!(
            result,
            Err(CoreError::Call(
                "sending the call membership took too long".into()
            ))
        );
        assert_eq!(started.elapsed(), CALL_STEP_LIMIT);
        // A step that answers in time keeps its result.
        assert_eq!(bounded("x", async { Ok(7) }).await, Ok(7));
    }
}

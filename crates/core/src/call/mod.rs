//! MatrixRTC calls (Phase 6): signalling here, media in `media`.
//!
//! Joining follows Element Call's compatibility mode (see `membership`):
//! 1. find our homeserver's LiveKit service (MSC4143 transport discovery);
//! 2. schedule a delayed empty membership (MSC4140), the crash-safe leave;
//! 3. publish our membership;
//! 4. get a LiveKit token for that service (`jwt`);
//! 5. connect to the SFU, publish the microphone and play the others
//!    (`media`);
//! 6. keep the delayed leave from firing (restart every 4 s), refresh the
//!    membership before it expires, and report the participants;
//! 7. multi-SFU: subscribe on every other member's SFU (their own call
//!    service, e.g. another homeserver's), opened and closed as members come
//!    and go;
//! 8. in an encrypted room, encrypt our media with our own key and send it
//!    to the other members, Olm-encrypted (`e2ee`);
//! 9. send our camera and screen share, and hand the front end everyone's
//!    video (`video`).
//!
//! Leaving fires the delayed leave at once (or sends the empty membership).

mod capture;
mod cleaning;
mod cue;
mod e2ee;
mod encoder;
mod jwt;
mod media;
pub(crate) mod membership;
mod own_membership;
mod participants;
pub(crate) mod ringing;
mod sfus;
mod sticky;
mod sticky_calls;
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
pub(crate) use self::cue::CueHandle;
use self::e2ee::KeyPlanner;
pub(crate) use self::e2ee::SECRET_LOG_TARGETS;
pub(crate) use self::encoder::{Available as VideoEncodersAvailable, Sending, tuned};
use self::media::{ConnectionShared, Publish, SfuConnection, SharedFlags};
pub(crate) use self::media::{MediaNotice, VideoSource};
use self::membership::MEMBERSHIP_EXPIRES;
use self::own_membership::{
    Format, Join, OwnMembership, REJOIN_GIVE_UP, join_content, keep_membership,
    schedule_delayed_leave, send_membership,
};
pub(crate) use self::participants::active_memberships;
use self::participants::{Ours, watch_participants};
use self::sfus::{Expected, Remotes, SfuManager, manage_sfus};
use self::video::Videos;
use crate::api::{
    AudioSettings, CallIntent, CallSounds, CoreError, CoreEvent, EncoderBackend, LocalVideo,
    RemoteCleaning, RoomId, RtcMode, RtcModeChoice, SoundSource, UserId, VideoKind, VideoQuality,
    VideoTrackId, VoiceCleaning,
};

/// Forgets the parsed sticky call memberships of `own`'s rooms (logout).
pub(crate) fn forget_sticky_memberships(own: &str) {
    sticky::forget_user(own);
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Per-user playback volumes of voices and of screen-share sound, shared
/// with the engine so participants carry the current values.
pub(crate) type UserVolumes = Arc<RwLock<BTreeMap<(SoundSource, UserId), u16>>>;

/// The volumes of `settings`, as [`UserVolumes`] holds them.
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

/// `user`'s playback volume for `source`, percent (100 when not set).
pub(crate) fn user_volume(volumes: &UserVolumes, user: &UserId, source: SoundSource) -> u16 {
    volumes
        .read()
        .ok()
        .and_then(|v| v.get(&(source, user.clone())).copied())
        .unwrap_or(100)
}

/// The local user's call.
pub(crate) struct CallSession {
    pub room_id: RoomId,
    room: Room,
    /// How our membership is sent, fixed for this call.
    format: Format,
    delay_id: Arc<Mutex<Option<String>>>,
    /// Our SFU, where we publish.
    own: Option<SfuConnection>,
    remotes: Remotes,
    flags: SharedFlags,
    cleaning: Cleaning,
    /// The call's video tracks, ours and the others'.
    videos: Videos,
    /// What our SFU connection announces about our microphone's cleaning.
    announce: watch::Sender<Option<&'static str>>,
    /// The live call-sound settings, read by the call's [`CueHandle`].
    sounds: watch::Sender<CallSounds>,
    own_identity: String,
    /// Media is end-to-end encrypted (the room is).
    pub encrypted: bool,
    /// The format this call uses, fixed for the whole join.
    pub mode: RtcMode,
    /// Receives the other members' call keys, in an encrypted room.
    key_handler: Option<EventHandlerHandle>,
    /// The notification we sent as the first member, to tell its declines.
    pub notification: Option<String>,
    /// SFU connection notices for the engine.
    pub notices: mpsc::Receiver<MediaNotice>,
    tasks: Vec<JoinHandle<()>>,
}

/// The audio side handed to a call.
pub(crate) struct CallAudio {
    pub voice: Option<crate::audio_session::Voice>,
    /// The call-sound settings when the call starts.
    pub sounds: CallSounds,
    pub outgoing: Option<twicecat_audio::Outgoing>,
    pub bitrate_kbps: u16,
    /// Cleaning other people's voices, and the per-user choices.
    pub cleaning: (RemoteCleaning, BTreeMap<UserId, VoiceCleaning>),
    /// What we announce about our microphone's cleaning ([`announcement`]).
    pub announce: Option<&'static str>,
    /// Where other voices are cleaned, for the audio stats.
    pub cleaning_backend: Option<crate::audio_session::CleaningBackend>,
}

/// The longest one network step of joining or leaving a call may take. The
/// SDK retries server errors and rate limits for minutes, and the core
/// handles no other command (a message, push-to-talk, leaving) meanwhile.
pub(super) const CALL_STEP_LIMIT: Duration = Duration::from_secs(20);

/// Runs one step of a join, failing it as `what` "took too long" after
/// [`CALL_STEP_LIMIT`].
async fn bounded<T>(
    what: &str,
    step: impl Future<Output = Result<T, CoreError>>,
) -> Result<T, CoreError> {
    tokio::time::timeout(CALL_STEP_LIMIT, step)
        .await
        .unwrap_or_else(|_| Err(CoreError::Call(format!("{what} took too long"))))
}

/// Rings the room: `ring` in a DM, a quiet `notification` elsewhere (as
/// Element Call). Returns the notification's event ID; a failure only
/// means nobody is rung.
async fn send_notification(
    room: &Room,
    membership_event: &str,
    intent: CallIntent,
) -> Option<String> {
    let ring = room.is_direct().await.unwrap_or(false);
    let content = ringing::notification_content(membership_event, ring, now_ms(), intent);
    let sent = tokio::time::timeout(CALL_STEP_LIMIT, async {
        // Sticky where the server supports it (as js-sdk): a device that
        // syncs late still gets it. Not knowing counts as not supported.
        let sticky = room
            .client()
            .supports_sticky_events()
            .await
            .unwrap_or(false);
        let send = room.send_raw(ringing::NOTIFICATION_EVENT, content);
        if sticky {
            send.with_sticky_duration(ringing::sticky_duration()).await
        } else {
            send.await
        }
    })
    .await;
    match sent {
        Ok(Ok(sent)) => Some(sent.response.event_id.to_string()),
        Ok(Err(_)) | Err(_) => {
            tracing::warn!("could not send the call notification");
            None
        }
    }
}

/// Our LiveKit service URL: `service_override`, or our homeserver's
/// (MSC4143 discovery, then `.well-known` `rtc_foci`, as the SDK does).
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
            // The service URL is optional now; a transport without one
            // (the `url` form) cannot mint a token, so it is skipped.
            #[allow(deprecated)] // `service_url` is the field we still need.
            RtcTransport::LiveKit(lk) => lk.service_url,
            #[allow(deprecated)] // the pre-MSC4195-final `livekit` type.
            RtcTransport::LegacyLiveKit(lk) => lk.service_url,
            _ => None,
        })
        .ok_or_else(|| CoreError::Call("this homeserver offers no call service".into()))
}

/// What the engine decides about a join, apart from the room.
pub(crate) struct JoinOptions<'a> {
    /// Publish here instead of on our homeserver's call service.
    pub service_override: Option<&'a str>,
    /// The user's choice of the membership format.
    pub rtc_mode: RtcModeChoice,
}

impl CallSession {
    /// Joins the room's call, publishing on `service_override` or our
    /// homeserver's call service. On failure nothing stays published.
    pub(crate) async fn join(
        client: &Client,
        room_id: RoomId,
        intent: CallIntent,
        audio: CallAudio,
        events: mpsc::Sender<CoreEvent>,
        volumes: UserVolumes,
        options: JoinOptions<'_>,
    ) -> Result<Self, CoreError> {
        let JoinOptions {
            service_override,
            rtc_mode,
        } = options;
        let sdk_id = crate::timeline::parse_room_id(&room_id)?;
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
        let encrypted = bounded("checking the room's encryption", async {
            room.latest_encryption_state().await.map_err(|_| {
                CoreError::Call("could not check whether the room is encrypted".into())
            })
        })
        .await?
        .is_encrypted();
        let version = room
            .version()
            .map_or_else(|| "1".to_owned(), |v| v.as_str().to_owned());
        // The format is chosen once, here, and kept for the whole join,
        // rejoins included. The members are read once: they also tell
        // whether we are the first, who rings the others.
        let own_identity = membership::member_id(&user_id, &device_id);
        let others: Vec<_> = active_memberships(&room)
            .await
            .into_iter()
            .filter(|m| m.backend_identity != own_identity)
            .collect();
        let first = others.is_empty();
        // The homeserver is asked only when the answer can matter, and a
        // hung lookup fails the join only when the user asked for Matrix 2.0.
        let sticky_supported = match rtc_mode {
            RtcModeChoice::Matrix2 => {
                bounded("checking the homeserver's features", async {
                    Ok(client.supports_sticky_events().await.unwrap_or(false))
                })
                .await?
            }
            RtcModeChoice::Automatic if membership::all_sticky(&others) => {
                bounded("checking the homeserver's features", async {
                    Ok(client.supports_sticky_events().await.unwrap_or(false))
                })
                .await
                .unwrap_or(false)
            }
            RtcModeChoice::Automatic | RtcModeChoice::Compatibility => false,
        };
        let mode = membership::choose_mode(rtc_mode, sticky_supported, &others);
        if rtc_mode == RtcModeChoice::Matrix2 && mode == RtcMode::Compatibility {
            tracing::warn!("Matrix 2.0 calls need sticky events; joining in compatibility mode");
        }
        tracing::info!(?rtc_mode, ?mode, "chose the MatrixRTC mode for this call");
        let format = if mode == RtcMode::Matrix2 {
            Format::new_sticky()
        } else {
            Format::State {
                state_key: membership::state_key(&user_id, &device_id, &version),
            }
        };

        // A delayed leave that timed out here but reached the server only
        // clears a membership that was never sent.
        let delay_id = bounded(
            "preparing the call membership",
            schedule_delayed_leave(client, &room, &format),
        )
        .await?;
        let joined_ms = now_ms();
        let content = join_content(
            &format,
            &Join {
                user_id: &user_id,
                device_id: &device_id,
                service_url: &service_url,
                room_id: room_id.as_str(),
                intent,
            },
            None,
            MEMBERSHIP_EXPIRES,
        );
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
            format: format.clone(),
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
            mode,
            key_handler: None,
            notification: None,
            notices,
            tasks: Vec::new(),
        };
        // Kept from now on: joining (the SFU above all) can take longer than
        // the delayed leave, and the server would send our leave meanwhile.
        let own_gone = Arc::new(Notify::new());
        session.tasks.push(tokio::spawn(keep_membership(
            OwnMembership {
                client: client.clone(),
                room: room.clone(),
                format,
                user_id: user_id.clone(),
                device_id: device_id.clone(),
                service_url: service_url.clone(),
                intent,
                delay_id,
                gone: own_gone.clone(),
                notices: to_engine.clone(),
                give_up_after: REJOIN_GIVE_UP,
            },
            joined_ms,
        )));
        // In an encrypted room: our first key, used at once, and the others'
        // keys as they arrive (registered before anyone can see us join).
        let keys = encrypted.then(|| KeyProvider::new(e2ee::key_provider_options()));
        let planner = keys.as_ref().map(|provider| {
            let first = e2ee::random_key();
            provider.set_key(
                &ParticipantIdentity(own_identity.clone()),
                0,
                first.to_vec(),
            );
            KeyPlanner::new(first, Instant::now())
        });
        if let Some(provider) = &keys {
            let provider = provider.clone();
            let room_id = room_id.as_str().to_owned();
            session.key_handler = Some(client.add_event_handler(
                move |event: Raw<AnyToDeviceEvent>, info: Option<EncryptionInfo>| {
                    let provider = provider.clone();
                    let room_id = room_id.clone();
                    async move { e2ee::receive_key(&event, info.as_ref(), &room_id, &provider) }
                },
            ));
        }
        let membership_event = match bounded(
            "sending the call membership",
            send_membership(&room, &session.format, content),
        )
        .await
        {
            Ok(id) => id,
            Err(e) => {
                session.leave().await;
                return Err(e);
            }
        };
        if first {
            session.notification = send_notification(&room, &membership_event, intent).await;
        }
        let shared = ConnectionShared {
            encryption: keys.as_ref().map(|provider| E2eeOptions {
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
        let own = match jwt::sfu_access(client, &service_url, room_id.as_str()).await {
            Ok(sfu) => {
                SfuConnection::connect(
                    service_url.clone(),
                    &sfu,
                    Some(Publish {
                        outgoing: audio.outgoing,
                        bitrate_kbps: audio.bitrate_kbps,
                        key_index: encrypted.then_some(key_index_rx),
                        announce: announce_rx,
                    }),
                    own_expected_rx,
                    &shared,
                )
                .await
            }
            Err(e) => Err(e),
        };
        match own {
            Ok(own) => session.own = Some(own),
            Err(e) => {
                session.leave().await;
                return Err(e);
            }
        }
        let (expected_tx, expected_rx) = watch::channel(Expected::new());
        let (recipients, recipients_rx) = watch::channel(Vec::new());
        if let (Some(provider), Some(planner)) = (keys, planner) {
            session.tasks.push(tokio::spawn(e2ee::distribute_keys(
                client.clone(),
                room_id.as_str().to_owned(),
                e2ee::OwnKeys {
                    identity: own_identity.clone(),
                    format: session.format.clone(),
                },
                planner,
                provider,
                key_index,
                recipients_rx,
            )));
        }

        session.tasks.push(tokio::spawn(
            videos.clone().report(room_id.clone(), events.clone()),
        ));
        let allow_local = allow_local_sfu(
            std::env::var(DEV_ALLOW_LOCAL_SFU).ok().as_deref(),
            client.homeserver().as_str(),
        );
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
                allow_local,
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
                allow_local,
            },
            own_expected,
            expected_rx,
            from_connections,
            to_engine,
        )));
        Ok(session)
    }

    /// Holds (or releases) our camera, screen share and its sound while our
    /// call membership is gone.
    pub(crate) fn set_held(&mut self, held: bool) {
        if let Some(own) = self.own.as_mut() {
            own.set_held(held);
        }
    }

    /// Mutes or unmutes our published microphone; others see the change.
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

    /// Applies a user's new playback volume for one of their sounds (and
    /// re-reports participants).
    pub(crate) fn set_user_volume(&self, user: &UserId, source: SoundSource, percent: u16) {
        if let Some(own) = &self.own {
            own.set_user_volume(user, source, percent);
        }
        for remote in self.remotes.lock().expect("remotes lock").values() {
            remote.set_user_volume(user, source, percent);
        }
        self.flags.changed.notify_one();
    }

    /// Applies new settings for cleaning: other people's voices, and what
    /// we announce about ours.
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

    /// Applies new call-sound settings to the running call, at once.
    pub(crate) fn set_sounds(&self, sounds: &CallSounds) {
        self.sounds.send_if_modified(|current| {
            let changed = current != sounds;
            if changed {
                *current = *sounds;
            }
            changed
        });
    }

    /// Sends our camera or screen share from `source` (the test pattern or
    /// a capture), replacing the one of that kind we send.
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

    /// Sends our track of `kind` again from the same source as `sending`
    /// says (the encoder in use was lost).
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

    /// The serial of the capture our track of `kind` sends, if it sends one.
    pub(crate) fn capture_serial(&self, kind: VideoKind) -> Option<CaptureSerial> {
        self.own.as_ref().and_then(|own| own.capture_serial(kind))
    }

    /// Sends the sound of our screen share too.
    #[cfg(target_os = "linux")]
    pub(crate) async fn start_share_sound(&mut self) -> Result<(), CoreError> {
        match self.own.as_mut() {
            Some(own) => own.start_share_sound().await,
            None => Err(CoreError::NotInCall),
        }
    }

    /// The quality and encoder of our track of `kind`, while we send one.
    pub(crate) fn video_sending(&self, kind: VideoKind) -> Option<(VideoQuality, EncoderBackend)> {
        self.own.as_ref().and_then(|own| own.video_sending(kind))
    }

    /// Stops sending our camera or screen share.
    pub(crate) async fn stop_video(&mut self, kind: VideoKind) {
        if let Some(own) = self.own.as_mut() {
            own.stop_video(kind).await;
        }
    }

    /// What we send.
    pub(crate) fn local_video(&self) -> LocalVideo {
        let sent = |kind| self.own.as_ref().and_then(|own| own.video_sent(kind));
        LocalVideo {
            camera: sent(VideoKind::Camera),
            screen: sent(VideoKind::Screen),
            screen_audio: self.own.as_ref().is_some_and(|own| own.share_sound_sent()),
        }
    }

    /// How the front end shows a received track; `false` when there is no
    /// such received track.
    pub(crate) fn set_video_view(
        &self,
        track: &VideoTrackId,
        width: u32,
        height: u32,
        visible: bool,
    ) -> bool {
        self.videos.set_view(track, width, height, visible)
    }

    /// Whether video tracks were reported (leaving reports none).
    pub(crate) fn has_video(&self) -> bool {
        self.videos.any_shown()
    }

    /// Leaves: stops the tasks and removes our membership.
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
        own_membership::remove(&self.room, &self.format, delay_id).await;
    }
}

/// The developer setting that lets other members' call services on loopback
/// be used (the local development stack runs two of them). Off otherwise:
/// inferring it from a loopback homeserver would also enable it for users
/// behind a local proxy or tunnel, and let any call member make us send our
/// OpenID token to a service on this machine. Only the integration test
/// scripts set it (`scripts/run-integration-tests.sh`); for one direct run,
/// `TWICECAT_DEV_ALLOW_LOCAL_SFU=1 cargo test ...` (or `cargo run ...`).
const DEV_ALLOW_LOCAL_SFU: &str = "TWICECAT_DEV_ALLOW_LOCAL_SFU";

/// The setting's value `1` turns it on, and only against a homeserver on
/// loopback (the local stack): left set against a real homeserver, it would
/// let any call member make us send requests to this machine. Anything else, or none, is off. The host is
/// parsed, not matched as text: `127.0.0.1.evil.example` is a name.
fn allow_local_sfu(value: Option<&str>, homeserver: &str) -> bool {
    value == Some("1") && homeserver_is_loopback(homeserver)
}

fn homeserver_is_loopback(homeserver: &str) -> bool {
    let Ok(url) = url::Url::parse(homeserver) else {
        return false;
    };
    match url.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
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

    #[test]
    fn loopback_services_of_other_members_need_the_explicit_dev_flag() {
        let local = "http://127.0.0.1:8008";
        assert!(!allow_local_sfu(None, local));
        assert!(!allow_local_sfu(Some(""), local));
        assert!(!allow_local_sfu(Some("0"), local));
        assert!(!allow_local_sfu(Some("true"), local));
        assert!(allow_local_sfu(Some("1"), local));
        assert!(allow_local_sfu(Some("1"), "http://localhost:8008/"));
        assert!(allow_local_sfu(Some("1"), "http://[::1]:8008"));
    }

    #[test]
    fn the_dev_flag_needs_a_loopback_homeserver_too() {
        for remote in [
            "https://matrix.example.org",
            "https://127.0.0.1.evil.example",
            "http://localhost.evil.example",
            "https://evil.example/127.0.0.1",
            "https://127.0.0.1@evil.example",
            "http://10.0.0.5:8008",
            "not a url",
            "",
        ] {
            assert!(!allow_local_sfu(Some("1"), remote), "{remote}");
        }
    }
}

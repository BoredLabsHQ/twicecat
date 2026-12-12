//! Matrix 2.0 (sticky `m.rtc.member`, MSC4354) memberships against the local
//! stack (`scripts/stack.sh up -d --wait && scripts/create-test-users.sh`):
//! alice's core is in a call and sees a member that Element Call in Matrix
//! 2.0 mode would send, from a plain SDK client (carol): in the participants,
//! in the room's call count, gone when she leaves or when the slot is closed.
//!
//! Alice's own membership in Matrix 2.0 mode (`RtcModeChoice::Matrix2`) is a
//! sticky `m.rtc.member` too: its fields, its delayed leave (kept away while
//! she lives, fired when her core dies, replaced by the leave when she
//! leaves), and audio between a Matrix 2.0 member and a Compatibility one.
//!
//! Uses alice and carol; bob stays untouched.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::calls::{allow_calls, membership_of};
use common::{
    DEFAULT_TIMEOUT, TestEnv, create_encrypted_room, create_room, expect_event, raw_login,
    start_core, start_core_with_audio, unique_room_name, wait_for_room,
};
use matrix_sdk::config::SyncSettings;
use matrix_sdk::ruma::api::client::message::get_message_events;
use matrix_sdk::ruma::api::client::state::send_state_event;
use matrix_sdk::ruma::events::StateEventType;
use serde_json::{Value, json};
use twicecat_core::CoreHandle;
use twicecat_core::api::{
    AUDIO_FRAME_LEN, AudioBackend, AudioProcessing, AudioSettings, CallIntent, CallState, Command,
    CoreEvent, InputMode, ListDiff, NoiseSuppression, Participant, RoomId, RtcModeChoice,
    VirtualAudio,
};
use twicecat_core::secrets::InMemorySecretStore;

/// What Element Call 0.30.1 sends when it joins in Matrix 2.0 mode
/// (matrix-js-sdk `makeMyMembership`), for `user` on `device`.
fn ec_join(user: &str, device: &str, member_id: &str, lk_jwt_url: &str, room_id: &str) -> Value {
    let mut content: Value = serde_json::from_str(include_str!("fixtures/ec_rtc_member_join.json"))
        .expect("fixture is JSON");
    content["member"] = json!({
        "device_id": device, "user_id": user, "id": member_id, "membership": "join",
    });
    content["msc4354_sticky_key"] = json!(member_id);
    content["transports"]["published"] = json!([{
        "type": "m.livekit", "livekit_service_url": lk_jwt_url, "livekit_alias": room_id,
    }]);
    content
}

/// What Element Call sends to leave (also as its delayed leave).
fn ec_leave(member_id: &str) -> Value {
    json!({
        "slot_id": "m.call#ROOM",
        "member": { "id": member_id, "membership": "leave" },
        "msc4354_sticky_key": member_id,
    })
}

async fn logged_in_core(dir: &std::path::Path, n: u8) -> CoreHandle {
    login(start_core(dir, Arc::new(InMemorySecretStore::new())), n).await
}

async fn login(mut core: CoreHandle, n: u8) -> CoreHandle {
    let env = TestEnv::load();
    core.commands
        .send(Command::LoginPassword {
            username: env.user(n).to_owned(),
            password: twicecat_core::api::Password::from(env.password(n)),
            server: None,
        })
        .await
        .unwrap();
    expect_event(&mut core, |e| matches!(e, CoreEvent::LoggedIn { .. })).await;
    expect_event(&mut core, |e| {
        matches!(
            e,
            CoreEvent::SyncState(twicecat_core::api::SyncState::Running)
        )
    })
    .await;
    core
}

async fn join(core: &mut CoreHandle, room_id: &str) {
    core.commands
        .send(Command::JoinCall {
            room_id: RoomId::from(room_id),
            intent: CallIntent::Audio,
        })
        .await
        .unwrap();
    let state = expect_event(core, |e| {
        matches!(
            e,
            CoreEvent::CallState(CallState::Connected { .. } | CallState::Left { .. })
        )
    })
    .await;
    assert!(
        matches!(state, CoreEvent::CallState(CallState::Connected { .. })),
        "{state:?}"
    );
}

/// What the core has reported so far about the call in one room.
#[derive(Default)]
struct Seen {
    participants: Vec<Participant>,
    active_call: Option<u32>,
    /// The accounts of the last `ActiveCall`.
    members: Vec<String>,
}

/// Reads events until `done` is satisfied by the last participants and the
/// last `ActiveCall` count of `room_id`.
async fn observe(
    core: &mut CoreHandle,
    seen: &mut Seen,
    room_id: &str,
    done: impl Fn(&Seen) -> bool,
) {
    let wait = async {
        loop {
            if done(seen) {
                return;
            }
            match core.events.recv().await {
                Some(CoreEvent::CallParticipants { diffs, .. }) => {
                    for diff in diffs {
                        ListDiff::apply(&diff, &mut seen.participants);
                    }
                }
                Some(CoreEvent::ActiveCall {
                    room_id: r,
                    participants,
                    members,
                }) if r.as_str() == room_id => {
                    seen.active_call = Some(participants);
                    seen.members = members
                        .iter()
                        .map(|m| m.user_id.as_str().to_owned())
                        .collect();
                }
                Some(_) => {}
                None => panic!("event channel closed"),
            }
        }
    };
    if tokio::time::timeout(DEFAULT_TIMEOUT, wait).await.is_err() {
        panic!(
            "timed out; participants {:?}, active call {:?}",
            seen.participants
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            seen.active_call
        );
    }
}

async fn send_sticky(room: &matrix_sdk::Room, content: Value) {
    room.send_raw("m.rtc.member", content)
        .with_sticky_duration(Duration::from_secs(3600))
        .await
        .expect("send the sticky membership");
}

async fn set_slot(admin: &matrix_sdk::Client, room_id: &str, status: &str) {
    let content = matrix_sdk::ruma::serde::Raw::new(&json!({
        "status": status,
        "application": { "type": "m.call" },
        "slot_id": "m.call#ROOM",
    }))
    .unwrap()
    .cast_unchecked();
    admin
        .send(send_state_event::v3::Request::new_raw(
            room_id.try_into().unwrap(),
            StateEventType::from("org.matrix.msc4143.rtc.slot"),
            "m.call#ROOM".to_owned(),
            content,
        ))
        .await
        .expect("set the slot");
}

async fn element_call_member_is_seen(encrypted: bool) {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let carol_id = env.user_id(3);
    let name = unique_room_name();
    let room_id = if encrypted {
        create_encrypted_room(&alice_raw, &name, Some(&carol_id)).await
    } else {
        create_room(&alice_raw, &name, Some(&carol_id)).await
    };
    carol_raw
        .join_room_by_id(&room_id)
        .await
        .expect("carol joins");
    let room = room_id.as_str();

    let dir = tempfile::tempdir().unwrap();
    let mut alice = logged_in_core(dir.path(), 1).await;
    wait_for_room(&mut alice, room).await;
    join(&mut alice, room).await;
    let mut seen = Seen::default();
    observe(&mut alice, &mut seen, room, |s| {
        s.participants.iter().any(|p| p.is_local)
    })
    .await;

    // Carol syncs only now, so that she knows alice's core device (an
    // encrypted sticky event needs her room key).
    carol_raw
        .sync_once(SyncSettings::default())
        .await
        .expect("carol syncs");
    let carol_room = carol_raw.get_room(&room_id).expect("carol knows the room");
    let carol_device = carol_raw.device_id().expect("device").to_string();

    // Element Call joins in Matrix 2.0 mode.
    let uuid = "5c1f3f0e-6f6e-4a53-9a58-1f3a1c1f2f11";
    let join_content = || ec_join(&carol_id, &carol_device, uuid, env.get("LK_JWT_URL"), room);
    send_sticky(&carol_room, join_content()).await;
    observe(&mut alice, &mut seen, room, |s| {
        s.participants.len() == 2 && s.active_call == Some(2)
    })
    .await;
    assert!(seen.members.contains(&carol_id), "{:?}", seen.members);
    let carol = seen
        .participants
        .iter()
        .find(|p| !p.is_local)
        .expect("carol is listed");
    // The ID is the LiveKit identity (sender and device), not the
    // `member.id` the sender chose: another member could copy that.
    assert_eq!(carol.id.as_str(), format!("{carol_id}:{carol_device}"));
    assert_eq!(carol.user_id.as_str(), carol_id);
    assert_eq!(carol.device_id.as_str(), carol_device);

    // She leaves: a sticky leave content, not an empty one.
    send_sticky(&carol_room, ec_leave(uuid)).await;
    observe(&mut alice, &mut seen, room, |s| {
        s.participants.len() == 1 && s.active_call == Some(1)
    })
    .await;

    // A closed slot hides a sticky member (state ones are not affected).
    send_sticky(&carol_room, join_content()).await;
    observe(&mut alice, &mut seen, room, |s| s.participants.len() == 2).await;
    set_slot(&alice_raw, room, "closed").await;
    observe(&mut alice, &mut seen, room, |s| {
        s.participants.len() == 1 && s.active_call == Some(1)
    })
    .await;
    set_slot(&alice_raw, room, "open").await;
    observe(&mut alice, &mut seen, room, |s| {
        s.participants.len() == 2 && s.active_call == Some(2)
    })
    .await;

    alice.commands.send(Command::LeaveCall).await.unwrap();
    expect_event(&mut alice, |e| {
        matches!(e, CoreEvent::CallState(CallState::Left { .. }))
    })
    .await;
    alice.commands.send(Command::Shutdown).await.unwrap();
}

#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_sticky_member_is_seen_joining_leaving_and_hidden_by_a_closed_slot() {
    element_call_member_is_seen(false).await;
}

#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_sticky_member_is_seen_in_an_encrypted_room() {
    element_call_member_is_seen(true).await;
}

mod matrix2 {
    //! Alice's side: she joins in Matrix 2.0 mode.

    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    const RATE: f32 = 48_000.0;
    const HEARD: f32 = 0.15;

    /// The `m.rtc.member` contents `user` sent in `room_id`, newest first
    /// (read by a plain client, from the timeline: a sticky event is one).
    async fn rtc_members_of(reader: &matrix_sdk::Client, room_id: &str, user: &str) -> Vec<Value> {
        let reply = reader
            .send(get_message_events::v3::Request::backward(
                room_id.try_into().unwrap(),
            ))
            .await
            .expect("read the timeline");
        reply
            .chunk
            .iter()
            .filter_map(|raw| raw.deserialize_as::<Value>().ok())
            .filter(|e| e["type"] == "m.rtc.member" && e["sender"] == user)
            .map(|e| e["content"].clone())
            .collect()
    }

    /// Waits until `user`'s newest `m.rtc.member` satisfies `done`.
    pub(super) async fn newest_member(
        reader: &matrix_sdk::Client,
        room_id: &str,
        user: &str,
        within: Duration,
        done: impl Fn(&Value) -> bool,
    ) -> Option<Value> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let newest = rtc_members_of(reader, room_id, user)
                .await
                .into_iter()
                .next();
            if let Some(content) = newest.filter(|c| done(c)) {
                return Some(content);
            }
            if tokio::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    pub(super) fn is_join(content: &Value) -> bool {
        content["member"]["membership"] == "join"
    }

    fn is_leave(content: &Value) -> bool {
        content["member"]["membership"] == "leave"
    }

    async fn use_mode(core: &mut CoreHandle, settings: AudioSettings) {
        core.commands
            .send(Command::UpdateAudioSettings(settings))
            .await
            .unwrap();
        expect_event(core, |e| matches!(e, CoreEvent::AudioSettings(_))).await;
    }

    fn matrix2() -> AudioSettings {
        AudioSettings {
            rtc_mode: RtcModeChoice::Matrix2,
            ..AudioSettings::default()
        }
    }

    /// A room for alice and carol where members may publish call memberships.
    pub(super) async fn room_for_alice_and_carol(
        encrypted: bool,
    ) -> (matrix_sdk::Client, matrix_sdk::Client, String) {
        let env = TestEnv::load();
        let alice_raw = raw_login(1).await;
        let carol_raw = raw_login(3).await;
        let (name, carol_id) = (unique_room_name(), env.user_id(3));
        let room_id = if encrypted {
            create_encrypted_room(&alice_raw, &name, Some(&carol_id)).await
        } else {
            create_room(&alice_raw, &name, Some(&carol_id)).await
        }
        .to_string();
        allow_calls(&alice_raw, &room_id).await;
        carol_raw
            .join_room_by_id(room_id.as_str().try_into().unwrap())
            .await
            .expect("carol joins");
        (alice_raw, carol_raw, room_id)
    }

    /// Alice's local participant, once the core reports it.
    async fn local_participant(core: &mut CoreHandle, room_id: &str) -> Participant {
        let mut seen = Seen::default();
        observe(core, &mut seen, room_id, |s| {
            s.participants.iter().any(|p| p.is_local)
        })
        .await;
        seen.participants
            .into_iter()
            .find(|p| p.is_local)
            .expect("the local participant")
    }

    #[tokio::test]
    #[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
    async fn alices_sticky_membership_is_kept_alive_and_replaced_by_a_leave() {
        let env = TestEnv::load();
        let alice_id = env.user_id(1);
        let (_alice_raw, carol_raw, room_id) = room_for_alice_and_carol(false).await;
        let dir = tempfile::tempdir().unwrap();
        let mut alice = logged_in_core(dir.path(), 1).await;
        wait_for_room(&mut alice, &room_id).await;
        use_mode(&mut alice, matrix2()).await;
        join(&mut alice, &room_id).await;
        let local = local_participant(&mut alice, &room_id).await;
        carol_raw
            .sync_once(SyncSettings::default())
            .await
            .expect("carol syncs");

        let joined = newest_member(&carol_raw, &room_id, &alice_id, DEFAULT_TIMEOUT, is_join)
            .await
            .expect("alice's sticky join");
        let id = joined["member"]["id"].as_str().expect("a member id");
        assert_eq!(id.len(), 36, "a UUID: {id}");
        assert_eq!(
            joined,
            json!({
                "slot_id": "m.call#ROOM",
                "application": { "type": "m.call", "intent": "m.audio" },
                "member": {
                    "user_id": alice_id,
                    "device_id": local.device_id.as_str(),
                    "id": id,
                    "membership": "join",
                },
                "transports": {
                    "published": [{
                        "type": "m.livekit",
                        "livekit_service_url": env.get("LK_JWT_URL"),
                        "livekit_alias": room_id,
                    }],
                    "can_subscribe": ["m.livekit"],
                },
                "msc4354_sticky_key": id,
            })
        );
        assert!(
            membership_of(&carol_raw, &room_id, &alice_id)
                .await
                .is_none(),
            "no state membership in Matrix 2.0 mode"
        );

        // Longer than the 18 s delayed leave: only the restarts keep her.
        tokio::time::sleep(Duration::from_secs(25)).await;
        let newest = rtc_members_of(&carol_raw, &room_id, &alice_id)
            .await
            .into_iter()
            .next()
            .expect("her membership");
        assert!(is_join(&newest), "still joined after 25 s: {newest}");
        assert_eq!(newest["member"]["id"], id, "the same join");

        alice.commands.send(Command::LeaveCall).await.unwrap();
        expect_event(&mut alice, |e| {
            matches!(e, CoreEvent::CallState(CallState::Left { .. }))
        })
        .await;
        let left = newest_member(&carol_raw, &room_id, &alice_id, DEFAULT_TIMEOUT, is_leave)
            .await
            .expect("her sticky leave");
        assert_eq!(left, ec_leave(id));
        alice.commands.send(Command::Shutdown).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
    async fn a_matrix2_member_whose_core_dies_is_removed_by_the_delayed_leave() {
        let env = TestEnv::load();
        let alice_id = env.user_id(1);
        let (_alice_raw, carol_raw, room_id) = room_for_alice_and_carol(false).await;
        // Alice's core runs on a runtime of its own, which is dropped
        // without her leaving: a crash.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let core = {
            let _guard = runtime.enter();
            start_core(dir.path(), Arc::new(InMemorySecretStore::new()))
        };
        let mut alice = login(core, 1).await;
        wait_for_room(&mut alice, &room_id).await;
        use_mode(&mut alice, matrix2()).await;
        join(&mut alice, &room_id).await;
        carol_raw
            .sync_once(SyncSettings::default())
            .await
            .expect("carol syncs");
        let joined = newest_member(&carol_raw, &room_id, &alice_id, DEFAULT_TIMEOUT, is_join)
            .await
            .expect("alice's sticky join");
        let id = joined["member"]["id"].as_str().expect("an id").to_owned();

        runtime.shutdown_background();
        let crashed = tokio::time::Instant::now();
        // 18 s of delay, from the last restart, plus the server's timer.
        let left = newest_member(
            &carol_raw,
            &room_id,
            &alice_id,
            Duration::from_secs(40),
            is_leave,
        )
        .await
        .expect("the delayed leave removed her");
        eprintln!(
            "the delayed leave came {:?} after the crash",
            crashed.elapsed()
        );
        assert_eq!(left, ec_leave(&id));
    }

    /// A microphone playing a `hz` tone, recording what it plays.
    struct Duplex {
        hz: f32,
        n: AtomicU64,
        played: Mutex<Vec<f32>>,
    }

    impl Duplex {
        fn new(hz: f32) -> Arc<Self> {
            Arc::new(Self {
                hz,
                n: AtomicU64::new(0),
                played: Mutex::default(),
            })
        }

        /// The tone's level in the last `seconds` of playback: the median of
        /// the levels of its quarter-second blocks (as in `call_media`).
        fn level(&self, hz: f32, seconds: f32) -> f32 {
            const BLOCK: usize = (RATE as usize) / 4;
            let played = self.played.lock().unwrap();
            let n = ((seconds * RATE) as usize).min(played.len());
            let w = 2.0 * std::f32::consts::PI * hz / RATE;
            let mut levels: Vec<f32> = played[played.len() - n..]
                .chunks_exact(BLOCK)
                .map(|block| {
                    let (mut re, mut im) = (0.0_f32, 0.0_f32);
                    for (i, s) in block.iter().enumerate() {
                        re += s * (w * i as f32).cos();
                        im += s * (w * i as f32).sin();
                    }
                    2.0 * (re * re + im * im).sqrt() / block.len() as f32
                })
                .collect();
            levels.sort_by(f32::total_cmp);
            levels.get(levels.len() / 2).copied().unwrap_or(0.0)
        }

        async fn heard(&self, hz: f32) -> f32 {
            let deadline = tokio::time::Instant::now() + DEFAULT_TIMEOUT;
            loop {
                let level = self.level(hz, 2.0);
                if level > HEARD || tokio::time::Instant::now() >= deadline {
                    return level;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
    }

    impl VirtualAudio for Duplex {
        fn capture(&self, frame: &mut [f32; AUDIO_FRAME_LEN]) {
            let start = self.n.fetch_add(AUDIO_FRAME_LEN as u64, Ordering::Relaxed);
            for (i, s) in frame.iter_mut().enumerate() {
                let t = (start + i as u64) as f32 / RATE;
                *s = 0.3 * (2.0 * std::f32::consts::PI * self.hz * t).sin();
            }
        }
        fn playback(&self, frame: &[f32; AUDIO_FRAME_LEN]) {
            self.played.lock().unwrap().extend_from_slice(frame);
        }
    }

    /// Settings that send a pure tone as is.
    fn tone_settings(rtc_mode: RtcModeChoice) -> AudioSettings {
        AudioSettings {
            processing: AudioProcessing {
                noise_suppression: NoiseSuppression::Off,
                auto_gain: false,
                ..AudioProcessing::default()
            },
            input_mode: InputMode::VoiceActivity {
                automatic: false,
                threshold_db: -100.0,
            },
            rtc_mode,
            ..AudioSettings::default()
        }
    }

    #[tokio::test]
    #[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
    async fn a_matrix2_member_and_a_compatibility_member_see_and_hear_each_other() {
        mixed_call(false).await;
    }

    /// The same call in an encrypted room: alice's sticky membership and her
    /// `m.rtc.encryption_key` reach carol (who reads it as a sticky member),
    /// carol's legacy key reaches alice, and a listener with a valid SFU
    /// token but no keys gets noise only.
    #[tokio::test]
    #[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
    async fn a_matrix2_member_and_a_compatibility_member_hear_each_other_with_call_encryption() {
        mixed_call(true).await;
    }

    /// A LiveKit listener with a token for the room's SFU and no call keys:
    /// what it decodes of `alice`'s audio, and the encryption type of the
    /// publication (as in `call_media`).
    async fn eavesdrop(
        client: &matrix_sdk::Client,
        room_id: &str,
        alice: &str,
    ) -> (
        livekit::prelude::Room,
        Arc<Mutex<Vec<f32>>>,
        Arc<Mutex<Option<String>>>,
    ) {
        use futures_util::StreamExt as _;
        use livekit::prelude::{RemoteTrack, Room, RoomEvent, RoomOptions};
        use livekit::webrtc::audio_stream::native::NativeAudioStream;
        use matrix_sdk::ruma::api::client::account::request_openid_token;

        let env = TestEnv::load();
        let openid = client
            .send(request_openid_token::v3::Request::new(
                client.user_id().unwrap().to_owned(),
            ))
            .await
            .unwrap();
        let body = json!({
            "room": room_id,
            "openid_token": {
                "access_token": openid.access_token,
                "token_type": openid.token_type,
                "matrix_server_name": openid.matrix_server_name,
                "expires_in": openid.expires_in.as_secs(),
            },
            "device_id": "LISTENER",
        });
        let reply = matrix_sdk::reqwest::Client::new()
            .post(format!("{}/sfu/get", env.get("LK_JWT_URL")))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        let (room, mut events) = Room::connect(
            reply["url"].as_str().unwrap(),
            reply["jwt"].as_str().unwrap(),
            RoomOptions::default(),
        )
        .await
        .expect("the listener connects");
        let heard = Arc::new(Mutex::new(Vec::new()));
        let encryption = Arc::new(Mutex::new(None));
        let (heard_tx, encryption_tx, alice) =
            (heard.clone(), encryption.clone(), alice.to_owned());
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                if let RoomEvent::TrackSubscribed {
                    track: RemoteTrack::Audio(track),
                    publication,
                    participant,
                } = event
                {
                    if !participant.identity().as_str().starts_with(&alice) {
                        continue;
                    }
                    *encryption_tx.lock().unwrap() =
                        Some(format!("{:?}", publication.encryption_type()));
                    let mut stream = NativeAudioStream::new(track.rtc_track(), 48_000, 1);
                    let heard = heard_tx.clone();
                    tokio::spawn(async move {
                        while let Some(frame) = stream.next().await {
                            heard
                                .lock()
                                .unwrap()
                                .extend(frame.data.iter().map(|s| f32::from(*s) / 32768.0));
                        }
                    });
                }
            }
        });
        (room, heard, encryption)
    }

    /// The median tone level of the last `seconds` of `samples`.
    fn level_of(samples: &[f32], hz: f32, seconds: f32) -> f32 {
        let recorder = Duplex::new(0.0);
        let mut frames = samples.chunks_exact(AUDIO_FRAME_LEN);
        for frame in &mut frames {
            recorder.playback(frame.try_into().expect("a whole frame"));
        }
        recorder.level(hz, seconds)
    }

    async fn mixed_call(encrypted: bool) {
        const ALICE_HZ: f32 = 1000.0;
        const CAROL_HZ: f32 = 600.0;
        let env = TestEnv::load();
        let (alice_raw, carol_raw, room_id) = room_for_alice_and_carol(encrypted).await;
        let (alice_audio, carol_audio) = (Duplex::new(ALICE_HZ), Duplex::new(CAROL_HZ));
        let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut alice = login(
            start_core_with_audio(
                dir_a.path(),
                Arc::new(InMemorySecretStore::new()),
                AudioBackend::Virtual(alice_audio.clone()),
            ),
            1,
        )
        .await;
        let mut carol = login(
            start_core_with_audio(
                dir_c.path(),
                Arc::new(InMemorySecretStore::new()),
                AudioBackend::Virtual(carol_audio.clone()),
            ),
            3,
        )
        .await;
        wait_for_room(&mut alice, &room_id).await;
        wait_for_room(&mut carol, &room_id).await;
        use_mode(&mut alice, tone_settings(RtcModeChoice::Matrix2)).await;
        use_mode(&mut carol, tone_settings(RtcModeChoice::Compatibility)).await;

        join(&mut alice, &room_id).await;
        join(&mut carol, &room_id).await;
        // The calls are encrypted exactly in an encrypted room.
        let (listener, overheard, encryption) = if encrypted {
            let (l, o, e) = eavesdrop(&carol_raw, &room_id, &env.user_id(1)).await;
            (Some(l), o, e)
        } else {
            (None, Arc::default(), Arc::default())
        };
        // Each is the other's participant, whichever format they sent.
        let mut seen_by_alice = Seen::default();
        let mut seen_by_carol = Seen::default();
        observe(&mut alice, &mut seen_by_alice, &room_id, |s| {
            s.participants
                .iter()
                .any(|p| p.user_id.as_str() == env.user_id(3))
        })
        .await;
        observe(&mut carol, &mut seen_by_carol, &room_id, |s| {
            s.participants
                .iter()
                .any(|p| p.user_id.as_str() == env.user_id(1))
        })
        .await;
        assert!(
            membership_of(&alice_raw, &room_id, &env.user_id(3))
                .await
                .is_some(),
            "carol sent a state membership"
        );
        assert!(
            membership_of(&alice_raw, &room_id, &env.user_id(1))
                .await
                .is_none(),
            "alice sent none"
        );

        tokio::time::sleep(Duration::from_secs(3)).await;
        let alice_hears = alice_audio.heard(CAROL_HZ).await;
        let carol_hears = carol_audio.heard(ALICE_HZ).await;
        eprintln!("alice hears carol: {alice_hears:.4}; carol hears alice: {carol_hears:.4}");
        assert!(alice_hears > HEARD, "alice hears carol: {alice_hears:.4}");
        assert!(carol_hears > HEARD, "carol hears alice: {carol_hears:.4}");
        if let Some(listener) = listener {
            let stranger = level_of(&overheard.lock().unwrap(), ALICE_HZ, 2.0);
            let encryption = encryption.lock().unwrap().clone();
            eprintln!("listener without keys: {stranger:.5}, publication {encryption:?}");
            assert_eq!(
                encryption.as_deref(),
                Some("Gcm"),
                "alice publishes encrypted"
            );
            // Decoding ciphertext gives some noise (up to 0.008), not the tone.
            assert!(stranger < 0.03, "listener without keys: {stranger:.4}");
            let _ = listener.close().await;
        }

        for core in [&alice, &carol] {
            core.commands.send(Command::LeaveCall).await.unwrap();
            core.commands.send(Command::Shutdown).await.unwrap();
        }
    }
}

mod automatic {
    //! Alice with `Automatic`: Matrix 2.0 only when everyone else is sticky.

    use super::matrix2::{is_join, newest_member, room_for_alice_and_carol};
    use super::*;
    use twicecat_core::api::RtcMode;

    /// What carol holds before alice joins.
    #[derive(Clone, Copy)]
    enum Carol {
        Nothing,
        Sticky,
        State,
    }

    /// Alice joins (as `Automatic`) a room where carol holds `carol`; returns
    /// the mode the core reports, and checks the membership alice sent.
    async fn alice_joins(carol: Carol, want: RtcMode) {
        let env = TestEnv::load();
        let alice_id = env.user_id(1);
        let (_alice_raw, carol_raw, room_id) = room_for_alice_and_carol(false).await;
        let room = room_id.as_str();
        let dir = tempfile::tempdir().unwrap();
        let mut alice = logged_in_core(dir.path(), 1).await;
        wait_for_room(&mut alice, room).await;

        if !matches!(carol, Carol::Nothing) {
            carol_raw
                .sync_once(SyncSettings::default())
                .await
                .expect("carol syncs");
            let carol_room = carol_raw.get_room(room.try_into().unwrap()).expect("room");
            let carol_id = env.user_id(3);
            let device = carol_raw.device_id().expect("device").to_string();
            match carol {
                Carol::Sticky => {
                    let uuid = "7d1f3f0e-6f6e-4a53-9a58-1f3a1c1f2f33";
                    let content = ec_join(&carol_id, &device, uuid, env.get("LK_JWT_URL"), room);
                    send_sticky(&carol_room, content).await;
                }
                Carol::State => {
                    // What Element Call sends in Compatibility mode.
                    let content = json!({
                        "application": "m.call",
                        "call_id": "",
                        "scope": "m.room",
                        "device_id": device,
                        "membershipID": format!("{carol_id}:{device}"),
                        "expires": 14_400_000,
                        "focus_active": { "type": "livekit", "focus_selection": "multi_sfu" },
                        "foci_preferred": [{
                            "type": "livekit",
                            "livekit_service_url": env.get("LK_JWT_URL"),
                            "livekit_alias": room,
                        }],
                    });
                    carol_room
                        .send_state_event_raw(
                            "org.matrix.msc3401.call.member",
                            &format!("_{carol_id}_{device}_m.call"),
                            content,
                        )
                        .await
                        .expect("carol's state membership");
                }
                Carol::Nothing => {}
            }
            // Alice's core knows carol's membership before she joins.
            let mut seen = Seen::default();
            observe(&mut alice, &mut seen, room, |s| s.active_call == Some(1)).await;
        }

        alice
            .commands
            .send(Command::JoinCall {
                room_id: RoomId::from(room),
                intent: CallIntent::Audio,
            })
            .await
            .unwrap();
        let mode = expect_event(&mut alice, |e| {
            matches!(
                e,
                CoreEvent::CallMode { .. } | CoreEvent::CallState(CallState::Left { .. })
            )
        })
        .await;
        assert!(
            matches!(&mode, CoreEvent::CallMode { room_id: r, mode } if r.as_str() == room && *mode == want),
            "{mode:?}"
        );
        // The mode comes before `Connected`.
        let state = expect_event(&mut alice, |e| matches!(e, CoreEvent::CallState(_))).await;
        assert!(
            matches!(state, CoreEvent::CallState(CallState::Connected { .. })),
            "{state:?}"
        );

        let sticky =
            newest_member(&carol_raw, room, &alice_id, Duration::from_secs(5), is_join).await;
        let state = common::calls::membership_of(&carol_raw, room, &alice_id).await;
        match want {
            RtcMode::Matrix2 => {
                assert!(sticky.is_some(), "a sticky membership");
                assert!(state.is_none(), "no state membership");
            }
            RtcMode::Compatibility => {
                assert!(sticky.is_none(), "no sticky membership");
                assert!(state.is_some(), "a state membership");
            }
        }
        alice.commands.send(Command::LeaveCall).await.unwrap();
        alice.commands.send(Command::Shutdown).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
    async fn joins_in_matrix2_when_the_other_member_is_sticky() {
        alice_joins(Carol::Sticky, RtcMode::Matrix2).await;
    }

    #[tokio::test]
    #[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
    async fn joins_in_compatibility_when_the_other_member_is_a_state_member() {
        alice_joins(Carol::State, RtcMode::Compatibility).await;
    }

    #[tokio::test]
    #[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
    async fn joins_in_compatibility_in_an_empty_room() {
        alice_joins(Carol::Nothing, RtcMode::Compatibility).await;
    }

    #[tokio::test]
    #[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
    async fn reports_that_the_server_supports_matrix2_after_login() {
        let env = TestEnv::load();
        let dir = tempfile::tempdir().unwrap();
        let mut core = start_core(dir.path(), Arc::new(InMemorySecretStore::new()));
        core.commands
            .send(Command::LoginPassword {
                username: env.user(1).to_owned(),
                password: twicecat_core::api::Password::from(env.password(1)),
                server: None,
            })
            .await
            .unwrap();
        let event = expect_event(&mut core, |e| {
            matches!(e, CoreEvent::CallModeSupport { .. })
        })
        .await;
        assert!(
            matches!(
                event,
                CoreEvent::CallModeSupport {
                    matrix2_available: true
                }
            ),
            "{event:?}"
        );
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

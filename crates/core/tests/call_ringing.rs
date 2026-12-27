//! Ringing and voice rooms against the local stack (`scripts/stack.sh up -d
//! --wait && scripts/create-test-users.sh`): MSC4075 notifications as
//! Element Call sends them, MSC4310 declines, call counts for the room list
//! and MSC3417 call rooms.
//!
//! Matrix 2.0 (MSC4354): alice in `RtcModeChoice::Matrix2` sends a sticky
//! notification; sticky notifications, sticky declines and a closed
//! `rtc.slot` sent by a plain SDK client (what Element Call does) ring,
//! stop rings and are ignored as js-sdk does.
//!
//! Uses alice and carol; bob stays untouched. Audio is silent and virtual.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use common::calls::allow_calls;
use common::{
    DEFAULT_TIMEOUT, TestEnv, create_dm, create_room, expect_event, leave_all_created,
    login_and_run, raw_login, start_core, start_core_with_audio, unique_room_name, wait_for_room,
};
use serde_json::{Value, json};
use twicecat_core::CoreHandle;
use twicecat_core::api::{
    AUDIO_FRAME_LEN, AudioBackend, AudioSettings, CallIntent, CallSounds, CallState, Command,
    CoreEvent, ListDiff, RoomId, RoomSummary, RtcModeChoice, VirtualAudio,
};
use twicecat_core::secrets::InMemorySecretStore;

async fn logged_in(dir: &std::path::Path, n: u8) -> CoreHandle {
    let env = TestEnv::load();
    let mut core = start_core(dir, Arc::new(InMemorySecretStore::new()));
    login_and_run(&mut core, &env, n).await;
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

/// A virtual speaker counting the frames it plays, and the audible ones.
#[derive(Default)]
struct Speaker {
    frames: AtomicU64,
    audible: AtomicU64,
}

impl VirtualAudio for Speaker {
    fn capture(&self, frame: &mut [f32; AUDIO_FRAME_LEN]) {
        frame.fill(0.0);
    }
    fn playback(&self, frame: &[f32; AUDIO_FRAME_LEN]) {
        self.frames.fetch_add(1, Ordering::Relaxed);
        if frame.iter().any(|s| s.abs() > 0.01) {
            self.audible.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl Speaker {
    /// Waits until the speaker played something audible.
    async fn until_ringing(&self) {
        let start = self.audible.load(Ordering::Relaxed);
        let wait = async {
            while self.audible.load(Ordering::Relaxed) == start {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(DEFAULT_TIMEOUT, wait)
            .await
            .expect("the ringtone plays");
    }

    /// Waits until nothing plays any more: no frame for 300 ms.
    async fn until_quiet(&self) {
        let wait = async {
            loop {
                let before = self.frames.load(Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(300)).await;
                if self.frames.load(Ordering::Relaxed) == before {
                    return;
                }
            }
        };
        tokio::time::timeout(DEFAULT_TIMEOUT, wait)
            .await
            .expect("the ringtone stops");
    }
}

/// carol with `speaker` as her audio device.
async fn carol_with(dir: &std::path::Path, speaker: &Arc<Speaker>) -> CoreHandle {
    let env = TestEnv::load();
    let audio = AudioBackend::Virtual(speaker.clone() as Arc<dyn VirtualAudio>);
    let mut core = start_core_with_audio(dir, Arc::new(InMemorySecretStore::new()), audio);
    login_and_run(&mut core, &env, 3).await;
    core
}

/// Waits until each predicate has matched some event, in any order (the
/// call watcher reports counts and rings as they come). Returns the events
/// that matched, in the predicates' order.
async fn expect_all(
    core: &mut CoreHandle,
    preds: &[&dyn Fn(&CoreEvent) -> bool],
) -> Vec<CoreEvent> {
    let mut got: Vec<Option<CoreEvent>> = vec![None; preds.len()];
    let wait = async {
        while got.iter().any(Option::is_none) {
            let Some(e) = core.events.recv().await else {
                panic!("event channel closed");
            };
            if let Some(i) = (0..preds.len()).find(|&i| got[i].is_none() && preds[i](&e)) {
                got[i] = Some(e);
            }
        }
    };
    if tokio::time::timeout(DEFAULT_TIMEOUT, wait).await.is_err() {
        panic!("timed out; matched so far: {got:?}");
    }
    got.into_iter().map(Option::unwrap).collect()
}

fn is_ring_in(e: &CoreEvent, room_id: &str) -> bool {
    matches!(e, CoreEvent::IncomingCall { room_id: r, .. } if r.as_str() == room_id)
}

fn is_stop_in(e: &CoreEvent, room_id: &str) -> bool {
    matches!(e, CoreEvent::RingingStopped { room_id: r } if r.as_str() == room_id)
}

fn is_count(e: &CoreEvent, room_id: &str, n: u32) -> bool {
    matches!(e, CoreEvent::ActiveCall { room_id: r, participants, .. } if r.as_str() == room_id && *participants == n)
}

/// A DM call (encrypted, as the SDK creates DMs) rings the other member;
/// answering stops it, and the room list counts the devices in the call.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_dm_call_rings_and_answering_stops_it() {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let room_id = create_dm(&alice_raw, &env.user_id(3)).await.to_string();
    carol_raw
        .join_room_by_id(room_id.as_str().try_into().unwrap())
        .await
        .unwrap();
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = logged_in(dir_a.path(), 1).await;
    let mut carol = logged_in(dir_c.path(), 3).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;

    join(&mut alice, &room_id).await;
    let mut got = expect_all(
        &mut carol,
        &[&|e| is_ring_in(e, &room_id), &|e| is_count(e, &room_id, 1)],
    )
    .await;
    match got.swap_remove(0) {
        CoreEvent::IncomingCall {
            caller,
            ring,
            intent,
            ..
        } => {
            assert_eq!(caller.as_str(), env.user_id(1));
            assert!(ring, "a DM call rings");
            assert_eq!(intent, CallIntent::Audio);
        }
        other => panic!("{other:?}"),
    }

    // Answering: the ring stops (before `Connected` arrives, so wait for
    // all three together).
    carol
        .commands
        .send(Command::JoinCall {
            room_id: RoomId::from(room_id.as_str()),
            intent: CallIntent::Audio,
        })
        .await
        .unwrap();
    expect_all(
        &mut carol,
        &[
            &|e| matches!(e, CoreEvent::CallState(CallState::Connected { .. })),
            &|e| is_stop_in(e, &room_id),
            &|e| is_count(e, &room_id, 2),
        ],
    )
    .await;

    for core in [&alice, &carol] {
        core.commands.send(Command::LeaveCall).await.unwrap();
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

/// Declining stops the ring here and tells the caller who declined.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn declining_stops_the_ring_and_tells_the_caller() {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let room_id = create_dm(&alice_raw, &env.user_id(3)).await.to_string();
    carol_raw
        .join_room_by_id(room_id.as_str().try_into().unwrap())
        .await
        .unwrap();
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = logged_in(dir_a.path(), 1).await;
    let mut carol = logged_in(dir_c.path(), 3).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;

    join(&mut alice, &room_id).await;
    expect_event(&mut carol, |e| is_ring_in(e, &room_id)).await;
    carol
        .commands
        .send(Command::DeclineCall {
            room_id: RoomId::from(room_id.as_str()),
        })
        .await
        .unwrap();
    expect_event(&mut carol, |e| is_stop_in(e, &room_id)).await;
    let declined = expect_event(&mut alice, |e| matches!(e, CoreEvent::CallDeclined { .. })).await;
    match declined {
        CoreEvent::CallDeclined {
            room_id: r,
            user_id,
        } => {
            assert_eq!(r.as_str(), room_id);
            assert_eq!(user_id.as_str(), env.user_id(3));
        }
        other => panic!("{other:?}"),
    }

    // Nothing rings any more: a second decline is refused.
    carol
        .commands
        .send(Command::DeclineCall {
            room_id: RoomId::from(room_id.as_str()),
        })
        .await
        .unwrap();
    expect_event(&mut carol, |e| matches!(e, CoreEvent::Error(_))).await;

    for core in [&alice, &carol] {
        core.commands.send(Command::LeaveCall).await.unwrap();
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

/// In a group room the first member's notification is quiet (`ring:
/// false`), and it stops when the call ends.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_group_call_notifies_quietly_until_it_ends() {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let room_id = create_room(&alice_raw, &unique_room_name(), Some(&env.user_id(3)))
        .await
        .to_string();
    allow_calls(&alice_raw, &room_id).await;
    carol_raw
        .join_room_by_id(room_id.as_str().try_into().unwrap())
        .await
        .unwrap();
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = logged_in(dir_a.path(), 1).await;
    let mut carol = logged_in(dir_c.path(), 3).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;

    join(&mut alice, &room_id).await;
    let note = expect_event(&mut carol, |e| is_ring_in(e, &room_id)).await;
    assert!(
        matches!(note, CoreEvent::IncomingCall { ring: false, .. }),
        "{note:?}"
    );
    alice.commands.send(Command::LeaveCall).await.unwrap();
    expect_all(
        &mut carol,
        &[&|e| is_stop_in(e, &room_id), &|e| is_count(e, &room_id, 0)],
    )
    .await;

    for core in [&alice, &carol] {
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

/// Alice, who is not in the call, learns who is: carol appears in the
/// members when she joins, and the set is empty when she leaves.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn the_room_list_learns_who_is_in_a_call() {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let room_id = create_room(&alice_raw, &unique_room_name(), Some(&env.user_id(3)))
        .await
        .to_string();
    allow_calls(&alice_raw, &room_id).await;
    carol_raw
        .join_room_by_id(room_id.as_str().try_into().unwrap())
        .await
        .unwrap();
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = logged_in(dir_a.path(), 1).await;
    let mut carol = logged_in(dir_c.path(), 3).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;

    join(&mut carol, &room_id).await;
    let joined = expect_event(&mut alice, |e| is_count(e, &room_id, 1)).await;
    match joined {
        CoreEvent::ActiveCall { members, .. } => {
            let ids: Vec<&str> = members.iter().map(|m| m.user_id.as_str()).collect();
            assert_eq!(ids, [env.user_id(3)]);
        }
        other => panic!("{other:?}"),
    }

    carol.commands.send(Command::LeaveCall).await.unwrap();
    let left = expect_event(&mut alice, |e| is_count(e, &room_id, 0)).await;
    match left {
        CoreEvent::ActiveCall { members, .. } => assert!(members.is_empty(), "{members:?}"),
        other => panic!("{other:?}"),
    }

    for core in [&alice, &carol] {
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

/// An MSC3417 call room is marked in the room list, a voice room.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn call_rooms_are_marked_in_the_room_list() {
    use matrix_sdk::ruma::api::client::room::create_room::v3::{CreationContent, Request};
    use matrix_sdk::ruma::room::RoomType;
    let alice_raw = raw_login(1).await;
    let mut content = CreationContent::new();
    content.room_type = Some(RoomType::from("org.matrix.msc3417.call"));
    let mut request = Request::new();
    request.name = Some(unique_room_name());
    request.creation_content = Some(matrix_sdk::ruma::serde::Raw::new(&content).unwrap());
    let room_id = alice_raw
        .create_room(request)
        .await
        .unwrap()
        .room_id()
        .to_string();

    let dir = tempfile::tempdir().unwrap();
    let mut alice = logged_in(dir.path(), 1).await;
    common::resend_room_list(&mut alice).await;
    let mut rooms: Vec<RoomSummary> = Vec::new();
    let wait = async {
        loop {
            if let Some(CoreEvent::RoomListChanged(diffs)) = alice.events.recv().await {
                for diff in diffs {
                    ListDiff::apply(&diff, &mut rooms);
                }
                if let Some(r) = rooms.iter().find(|r| r.id.as_str() == room_id) {
                    if r.is_call_room {
                        return r.clone();
                    }
                    eprintln!("listed, not (yet) as a call room: {r:?}");
                }
            }
        }
    };
    let summary = tokio::time::timeout(DEFAULT_TIMEOUT, wait)
        .await
        .expect("listed as a call room");
    assert!(!summary.is_dm && !summary.is_space);
    alice.commands.send(Command::Shutdown).await.unwrap();
}

/// A DM ring plays the ringtone on carol's output device; `SilenceRinging`
/// stops the tone and keeps the ring, which can still be declined.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_dm_ring_plays_the_ringtone_until_silenced() {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let room_id = create_dm(&alice_raw, &env.user_id(3)).await.to_string();
    carol_raw
        .join_room_by_id(room_id.as_str().try_into().unwrap())
        .await
        .unwrap();
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let speaker = Arc::new(Speaker::default());
    let mut alice = logged_in(dir_a.path(), 1).await;
    let mut carol = carol_with(dir_c.path(), &speaker).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;
    speaker.until_quiet().await;

    join(&mut alice, &room_id).await;
    expect_event(&mut carol, |e| is_ring_in(e, &room_id)).await;
    speaker.until_ringing().await;
    carol.commands.send(Command::SilenceRinging).await.unwrap();
    speaker.until_quiet().await;

    // Still ringing: the decline goes through.
    carol
        .commands
        .send(Command::DeclineCall {
            room_id: RoomId::from(room_id.as_str()),
        })
        .await
        .unwrap();
    expect_event(&mut carol, |e| is_stop_in(e, &room_id)).await;
    expect_event(&mut alice, |e| matches!(e, CoreEvent::CallDeclined { .. })).await;

    for core in [&alice, &carol] {
        core.commands.send(Command::LeaveCall).await.unwrap();
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

/// Answering stops the ringtone: no tone during a call.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn answering_stops_the_ringtone() {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let room_id = create_dm(&alice_raw, &env.user_id(3)).await.to_string();
    carol_raw
        .join_room_by_id(room_id.as_str().try_into().unwrap())
        .await
        .unwrap();
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let speaker = Arc::new(Speaker::default());
    let mut alice = logged_in(dir_a.path(), 1).await;
    let mut carol = carol_with(dir_c.path(), &speaker).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;
    // The call's own join cue is audible on this speaker; this test is
    // about the ringtone, so call sounds are off.
    carol
        .commands
        .send(Command::UpdateAudioSettings(AudioSettings {
            call_sounds: CallSounds {
                enabled: false,
                ..CallSounds::default()
            },
            ..AudioSettings::default()
        }))
        .await
        .unwrap();
    expect_event(&mut carol, |e| matches!(e, CoreEvent::AudioSettings(_))).await;

    join(&mut alice, &room_id).await;
    expect_event(&mut carol, |e| is_ring_in(e, &room_id)).await;
    speaker.until_ringing().await;
    carol
        .commands
        .send(Command::JoinCall {
            room_id: RoomId::from(room_id.as_str()),
            intent: CallIntent::Audio,
        })
        .await
        .unwrap();
    expect_all(
        &mut carol,
        &[
            &|e| matches!(e, CoreEvent::CallState(CallState::Connected { .. })),
            &|e| is_stop_in(e, &room_id),
        ],
    )
    .await;
    // The call itself plays to the same virtual speaker (silence from
    // alice's virtual microphone): the tone is gone once nothing audible
    // arrives for longer than the tone's two-second rest.
    let wait = async {
        loop {
            let before = speaker.audible.load(Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(3200)).await;
            if speaker.audible.load(Ordering::Relaxed) == before {
                return;
            }
        }
    };
    tokio::time::timeout(DEFAULT_TIMEOUT, wait)
        .await
        .expect("no tone in a call");

    for core in [&alice, &carol] {
        core.commands.send(Command::LeaveCall).await.unwrap();
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

// ---- Matrix 2.0: sticky notifications, sticky declines, the slot ----------

/// Puts `core` in Matrix 2.0 mode for its next call.
async fn use_matrix2(core: &mut CoreHandle) {
    core.commands
        .send(Command::UpdateAudioSettings(AudioSettings {
            rtc_mode: RtcModeChoice::Matrix2,
            ..AudioSettings::default()
        }))
        .await
        .unwrap();
    expect_event(core, |e| matches!(e, CoreEvent::AudioSettings(_))).await;
}

/// The events of `room_id`, newest first, as the server serves them.
async fn room_events(reader: &matrix_sdk::Client, room_id: &str) -> Vec<Value> {
    use matrix_sdk::ruma::api::client::message::get_message_events;
    reader
        .send(get_message_events::v3::Request::backward(
            room_id.try_into().unwrap(),
        ))
        .await
        .expect("read the timeline")
        .chunk
        .iter()
        .filter_map(|raw| raw.deserialize_as::<Value>().ok())
        .collect()
}

/// The newest event of `event_type` that `sender` sent in `room_id`.
async fn newest_of(
    reader: &matrix_sdk::Client,
    room_id: &str,
    event_type: &str,
    sender: &str,
) -> Value {
    for _ in 0..40 {
        let found = room_events(reader, room_id)
            .await
            .into_iter()
            .find(|e| e["type"] == event_type && e["sender"] == sender);
        if let Some(found) = found {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("no {event_type} from {sender}");
}

async fn send_sticky(room: &matrix_sdk::Room, event_type: &str, content: Value) -> String {
    room.send_raw(event_type, content)
        .with_sticky_duration(Duration::from_secs(120))
        .await
        .expect("send the sticky event")
        .response
        .event_id
        .to_string()
}

/// A room for alice and carol where members may publish call memberships,
/// with carol joined (not encrypted, so a plain client can read it).
async fn open_room(env: &TestEnv) -> (matrix_sdk::Client, matrix_sdk::Client, String) {
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let room_id = create_room(&alice_raw, &unique_room_name(), Some(&env.user_id(3)))
        .await
        .to_string();
    allow_calls(&alice_raw, &room_id).await;
    carol_raw
        .join_room_by_id(room_id.as_str().try_into().unwrap())
        .await
        .unwrap();
    (alice_raw, carol_raw, room_id)
}

/// Element Call's Matrix 2.0 join, from `user` on `device`.
fn ec_join(user: &str, device: &str, member_id: &str, room_id: &str) -> Value {
    let mut content: Value = serde_json::from_str(include_str!("fixtures/ec_rtc_member_join.json"))
        .expect("fixture is JSON");
    content["member"] = json!({
        "device_id": device, "user_id": user, "id": member_id, "membership": "join",
    });
    content["msc4354_sticky_key"] = json!(member_id);
    content["transports"]["published"] = json!([{
        "type": "m.livekit", "livekit_service_url": "http://127.0.0.1:1", "livekit_alias": room_id,
    }]);
    content
}

/// Element Call's notification of its join, mentioning `callee`.
fn ec_notification(member_event: &str, callee: &str) -> Value {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    json!({
        "slot_id": "m.call#ROOM",
        "m.mentions": { "user_ids": [callee], "room": false },
        "notification_type": "ring",
        "m.relates_to": { "event_id": member_event, "rel_type": "m.reference" },
        "sender_ts": now,
        "lifetime": 90_000,
        "msc4354_sticky_key": "m.call#ROOM",
        "m.call.intent": "audio",
    })
}

/// A call from Matrix 2.0 alice goes out as a sticky notification, with
/// its lifetime and 20 s, and rings carol as before.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_matrix2_call_sends_a_sticky_notification() {
    let env = TestEnv::load();
    let (alice_raw, _carol_raw, room_id) = open_room(&env).await;
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = logged_in(dir_a.path(), 1).await;
    let mut carol = logged_in(dir_c.path(), 3).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;
    use_matrix2(&mut alice).await;

    join(&mut alice, &room_id).await;
    let ring = expect_event(&mut carol, |e| is_ring_in(e, &room_id)).await;
    assert!(
        matches!(ring, CoreEvent::IncomingCall { ring: false, .. }),
        "{ring:?}"
    );
    let note = newest_of(
        &alice_raw,
        &room_id,
        "org.matrix.msc4075.rtc.notification",
        &env.user_id(1),
    )
    .await;
    assert_eq!(
        note["msc4354_sticky"]["duration_ms"], 110_000,
        "sticky for the lifetime and 20 s: {note}"
    );
    // The content is the same as in Compatibility mode.
    assert_eq!(note["content"]["lifetime"], 90_000);
    assert_eq!(note["content"]["slot_id"], "m.call#ROOM");

    for core in [&alice, &carol] {
        core.commands.send(Command::LeaveCall).await.unwrap();
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

/// A DM call from Matrix 2.0 alice rings carol; answering stops the ring.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_matrix2_dm_call_rings_and_answering_stops_it() {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let room_id = create_dm(&alice_raw, &env.user_id(3)).await.to_string();
    carol_raw
        .join_room_by_id(room_id.as_str().try_into().unwrap())
        .await
        .unwrap();
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = logged_in(dir_a.path(), 1).await;
    let mut carol = logged_in(dir_c.path(), 3).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;
    use_matrix2(&mut alice).await;

    join(&mut alice, &room_id).await;
    let ring = expect_event(&mut carol, |e| is_ring_in(e, &room_id)).await;
    assert!(
        matches!(ring, CoreEvent::IncomingCall { ring: true, .. }),
        "a DM call rings: {ring:?}"
    );
    carol
        .commands
        .send(Command::JoinCall {
            room_id: RoomId::from(room_id.as_str()),
            intent: CallIntent::Audio,
        })
        .await
        .unwrap();
    expect_all(
        &mut carol,
        &[
            &|e| matches!(e, CoreEvent::CallState(CallState::Connected { .. })),
            &|e| is_stop_in(e, &room_id),
        ],
    )
    .await;

    for core in [&alice, &carol] {
        core.commands.send(Command::LeaveCall).await.unwrap();
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

/// Carol declines a Matrix 2.0 DM call: her ring stops and alice is told.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn declining_a_matrix2_dm_call_stops_the_ring_and_tells_alice() {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let room_id = create_dm(&alice_raw, &env.user_id(3)).await.to_string();
    carol_raw
        .join_room_by_id(room_id.as_str().try_into().unwrap())
        .await
        .unwrap();
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = logged_in(dir_a.path(), 1).await;
    let mut carol = logged_in(dir_c.path(), 3).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;
    use_matrix2(&mut alice).await;

    join(&mut alice, &room_id).await;
    expect_event(&mut carol, |e| is_ring_in(e, &room_id)).await;
    carol
        .commands
        .send(Command::DeclineCall {
            room_id: RoomId::from(room_id.as_str()),
        })
        .await
        .unwrap();
    expect_event(&mut carol, |e| is_stop_in(e, &room_id)).await;
    let declined = expect_event(&mut alice, |e| matches!(e, CoreEvent::CallDeclined { .. })).await;
    assert!(
        matches!(&declined, CoreEvent::CallDeclined { user_id, .. } if user_id.as_str() == env.user_id(3)),
        "{declined:?}"
    );

    for core in [&alice, &carol] {
        core.commands.send(Command::LeaveCall).await.unwrap();
        core.commands.send(Command::Shutdown).await.unwrap();
    }
}

/// A sticky notification from a member in Matrix 2.0 mode (what Element
/// Call sends) rings alice, and a sticky decline of hers, keyed by the
/// notification's event ID and sent from another of her devices, stops it.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_sticky_notification_rings_and_a_sticky_decline_from_another_device_stops_it() {
    let env = TestEnv::load();
    let (alice_raw, carol_raw, room_id) = open_room(&env).await;
    let (dir_a, dir_c) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = logged_in(dir_a.path(), 1).await;
    // Carol's core only has to know the room, so that she can send.
    let mut carol = logged_in(dir_c.path(), 3).await;
    wait_for_room(&mut alice, &room_id).await;
    wait_for_room(&mut carol, &room_id).await;
    carol.commands.send(Command::Shutdown).await.unwrap();

    let carol_room = carol_raw
        .sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .map(|_| carol_raw.get_room(room_id.as_str().try_into().unwrap()))
        .unwrap()
        .expect("carol has the room");
    let member = send_sticky(
        &carol_room,
        "m.rtc.member",
        ec_join(
            &env.user_id(3),
            "CAROLEC",
            "11111111-2222-4333-8444-555555555555",
            &room_id,
        ),
    )
    .await;
    let note = send_sticky(
        &carol_room,
        "org.matrix.msc4075.rtc.notification",
        ec_notification(&member, &env.user_id(1)),
    )
    .await;
    let ring = expect_event(&mut alice, |e| is_ring_in(e, &room_id)).await;
    assert!(
        matches!(&ring, CoreEvent::IncomingCall { caller, ring: true, .. } if caller.as_str() == env.user_id(3)),
        "{ring:?}"
    );

    // Her other device declines: the decline's key is the notification.
    let alice_room = alice_raw
        .sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .map(|_| alice_raw.get_room(room_id.as_str().try_into().unwrap()))
        .unwrap()
        .expect("alice has the room");
    alice_room
        .send_raw(
            "org.matrix.msc4310.rtc.decline",
            json!({ "msc4354_sticky_key": note, "m.mentions": { "user_ids": [env.user_id(3)] } }),
        )
        .with_sticky_duration(Duration::from_secs(120))
        .await
        .expect("send the sticky decline");
    expect_event(&mut alice, |e| is_stop_in(e, &room_id)).await;

    alice.commands.send(Command::Shutdown).await.unwrap();
    leave_the_ringing_room(&room_id).await;
}

/// Alice's call is declined by carol with a sticky decline keyed by
/// alice's notification: alice is told.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_sticky_decline_keyed_by_our_notification_tells_us() {
    let env = TestEnv::load();
    let (alice_raw, carol_raw, room_id) = open_room(&env).await;
    let dir_a = tempfile::tempdir().unwrap();
    let mut alice = logged_in(dir_a.path(), 1).await;
    wait_for_room(&mut alice, &room_id).await;
    use_matrix2(&mut alice).await;
    join(&mut alice, &room_id).await;

    let note = newest_of(
        &alice_raw,
        &room_id,
        "org.matrix.msc4075.rtc.notification",
        &env.user_id(1),
    )
    .await;
    let note_id = note["event_id"].as_str().unwrap().to_owned();
    let carol_room = carol_raw
        .sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .map(|_| carol_raw.get_room(room_id.as_str().try_into().unwrap()))
        .unwrap()
        .expect("carol has the room");
    send_sticky(
        &carol_room,
        "org.matrix.msc4310.rtc.decline",
        json!({ "msc4354_sticky_key": note_id, "m.mentions": { "user_ids": [env.user_id(1)] } }),
    )
    .await;
    let declined = expect_event(&mut alice, |e| matches!(e, CoreEvent::CallDeclined { .. })).await;
    assert!(
        matches!(&declined, CoreEvent::CallDeclined { user_id, .. } if user_id.as_str() == env.user_id(3)),
        "{declined:?}"
    );

    alice.commands.send(Command::LeaveCall).await.unwrap();
    alice.commands.send(Command::Shutdown).await.unwrap();
}

/// Alice leaves `room_id`, for a test that leaves her a live call: its
/// member is never withdrawn, so for the ring's 90 s every later core of
/// hers, in this binary or a later one, would ring for it and play the
/// ringtone over what that test records.
async fn leave_the_ringing_room(room_id: &str) {
    let room_id = room_id.try_into().expect("room ID");
    leave_all_created(1, &[room_id]).await;
}

/// carol's Compatibility membership (a state event, which a closed slot
/// does not hide) and a sticky notification from her for alice, in a room
/// whose slot is closed when `slot_closed`. Returns alice's events seen
/// within `wait`.
async fn ring_from_state_member(slot_closed: bool, wait: Duration) -> (bool, bool, String) {
    use matrix_sdk::ruma::api::client::state::send_state_event;
    use matrix_sdk::ruma::events::StateEventType;
    let env = TestEnv::load();
    let (alice_raw, carol_raw, room_id) = open_room(&env).await;
    if slot_closed {
        alice_raw
            .send(send_state_event::v3::Request::new_raw(
                room_id.as_str().try_into().unwrap(),
                StateEventType::from("org.matrix.msc4143.rtc.slot"),
                "m.call#ROOM".to_owned(),
                matrix_sdk::ruma::serde::Raw::new(&json!({
                    "status": "closed",
                    "application": { "type": "m.call" },
                    "slot_id": "m.call#ROOM",
                }))
                .unwrap()
                .cast_unchecked(),
            ))
            .await
            .expect("close the slot");
    }
    let dir_a = tempfile::tempdir().unwrap();
    let mut alice = logged_in(dir_a.path(), 1).await;
    wait_for_room(&mut alice, &room_id).await;

    let (carol, device) = (env.user_id(3), "CAROLDEV");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let member = json!({
        "application": "m.call", "call_id": "", "scope": "m.room",
        "device_id": device, "expires": 3_600_000, "created_ts": now,
        "focus_active": { "type": "livekit", "focus_selection": "oldest_membership" },
        "foci_preferred": [{
            "type": "livekit", "livekit_service_url": "http://127.0.0.1:1",
            "livekit_alias": room_id,
        }],
    });
    carol_raw
        .send(send_state_event::v3::Request::new_raw(
            room_id.as_str().try_into().unwrap(),
            StateEventType::from("org.matrix.msc3401.call.member"),
            format!("_{carol}_{device}_m.call"),
            matrix_sdk::ruma::serde::Raw::new(&member)
                .unwrap()
                .cast_unchecked(),
        ))
        .await
        .expect("carol's membership");
    let carol_room = carol_raw
        .sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .map(|_| carol_raw.get_room(room_id.as_str().try_into().unwrap()))
        .unwrap()
        .expect("carol has the room");
    let member_event = room_events(&carol_raw, &room_id).await[0]["event_id"]
        .as_str()
        .unwrap()
        .to_owned();
    send_sticky(
        &carol_room,
        "org.matrix.msc4075.rtc.notification",
        ec_notification(&member_event, &env.user_id(1)),
    )
    .await;
    let (mut rang, mut counted) = (false, false);
    let watch = async {
        while let Some(e) = alice.events.recv().await {
            rang |= is_ring_in(&e, &room_id);
            counted |= is_count(&e, &room_id, 1);
            // The count and the ring come from different watchers, in no
            // fixed order: stopping at the ring would judge the count too
            // early. (With a closed slot there is no ring: the wait runs out.)
            if rang && counted {
                return;
            }
        }
    };
    let _ = tokio::time::timeout(wait, watch).await;
    alice.commands.send(Command::Shutdown).await.unwrap();
    leave_the_ringing_room(&room_id).await;
    (rang, counted, room_id)
}

/// Without a slot a ring rings (the control of the next test).
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot() {
    let (rang, counted, room) = ring_from_state_member(false, DEFAULT_TIMEOUT).await;
    assert!(rang && counted, "{room}: rang {rang}, counted {counted}");
}

/// A closed `rtc.slot` stops a ring, even from a Compatibility member, who
/// stays visible in the call. Sliding sync never delivers the slot, so the
/// core has to ask the server.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_closed_slot_stops_a_ring() {
    let (rang, counted, room) = ring_from_state_member(true, Duration::from_secs(8)).await;
    assert!(!rang, "{room}: rang for a closed slot");
    assert!(counted, "{room}: the state member is still counted");
}

/// A sticky notification that no timeline carries (it is buried under later
/// messages before alice's core first syncs) still rings, and the sticky
/// decline of her other device stops it: both come in the sync's sticky
/// extension only.
#[tokio::test]
#[ignore = "needs local homeserver: scripts/stack.sh up -d --wait"]
async fn a_sticky_ring_outside_the_timeline_rings_and_is_declined() {
    let env = TestEnv::load();
    let (alice_raw, carol_raw, room_id) = open_room(&env).await;
    let carol_room = carol_raw
        .sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .map(|_| carol_raw.get_room(room_id.as_str().try_into().unwrap()))
        .unwrap()
        .expect("carol has the room");
    let member = send_sticky(
        &carol_room,
        "m.rtc.member",
        ec_join(
            &env.user_id(3),
            "CAROLEC",
            "11111111-2222-4333-8444-555555555555",
            &room_id,
        ),
    )
    .await;
    let note = send_sticky(
        &carol_room,
        "org.matrix.msc4075.rtc.notification",
        ec_notification(&member, &env.user_id(1)),
    )
    .await;
    for i in 0..60 {
        carol_room
            .send_raw(
                "m.room.message",
                json!({ "msgtype": "m.text", "body": format!("m{i}") }),
            )
            .await
            .expect("bury the notification");
    }
    let dir_a = tempfile::tempdir().unwrap();
    let mut alice = logged_in(dir_a.path(), 1).await;
    wait_for_room(&mut alice, &room_id).await;
    let ring = expect_event(&mut alice, |e| is_ring_in(e, &room_id)).await;
    assert!(
        matches!(&ring, CoreEvent::IncomingCall { caller, .. } if caller.as_str() == env.user_id(3)),
        "{ring:?}"
    );

    let alice_room = alice_raw
        .sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .map(|_| alice_raw.get_room(room_id.as_str().try_into().unwrap()))
        .unwrap()
        .expect("alice has the room");
    send_sticky(
        &alice_room,
        "org.matrix.msc4310.rtc.decline",
        json!({ "msc4354_sticky_key": note, "m.mentions": { "user_ids": [env.user_id(3)] } }),
    )
    .await;
    expect_event(&mut alice, |e| is_stop_in(e, &room_id)).await;

    alice.commands.send(Command::Shutdown).await.unwrap();
    leave_the_ringing_room(&room_id).await;
}

//! Matrix 2.0 (sticky `m.rtc.member`, MSC4354) memberships against the local
//! stack (`scripts/stack.sh up -d --wait && scripts/create-test-users.sh`):
//! alice's core is in a call and sees a member that Element Call in Matrix
//! 2.0 mode would send, from a plain SDK client (carol): in the participants,
//! in the room's call count, gone when she leaves or when the slot is closed.
//!
//! Uses alice and carol; bob stays untouched.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{
    DEFAULT_TIMEOUT, TestEnv, create_encrypted_room, create_room, expect_event, raw_login,
    start_core, unique_room_name, wait_for_room,
};
use matrix_sdk::config::SyncSettings;
use matrix_sdk::ruma::api::client::state::send_state_event;
use matrix_sdk::ruma::events::StateEventType;
use serde_json::{Value, json};
use twicecat_core::CoreHandle;
use twicecat_core::api::{
    CallIntent, CallState, Command, CoreEvent, ListDiff, Participant, RoomId,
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
    let env = TestEnv::load();
    let mut core = start_core(dir, Arc::new(InMemorySecretStore::new()));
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

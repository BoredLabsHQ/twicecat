//! Back-pagination, read receipts and typing notices against the local
//! homeserver (`docker compose up -d --wait && scripts/create-test-users.sh`).
//!
//! Alice and carol take part, never bob (see `timeline.rs`). Nothing here
//! prints message bodies.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::unique_room_name;
use common::wait_for_room;
use common::{TestEnv, create_room, expect_event, raw_login, send_text, start_core};
use twicecat_core::CoreHandle;
use twicecat_core::api::{
    Command, CoreEvent, ListDiff, PaginationState, Password, RoomId, SyncState, TimelineItem,
    TimelineItemKind,
};
use twicecat_core::secrets::InMemorySecretStore;

async fn login_and_run(core: &mut CoreHandle, env: &TestEnv, n: u8) {
    core.commands
        .send(Command::LoginPassword {
            username: env.user(n).to_owned(),
            password: Password::from(env.password(n)),
            server: None,
        })
        .await
        .unwrap();
    expect_event(core, |e| matches!(e, CoreEvent::LoggedIn { .. })).await;
    expect_event(core, |e| {
        matches!(e, CoreEvent::SyncState(SyncState::Running))
    })
    .await;
}

async fn open_room(core: &mut CoreHandle, room: &str) {
    wait_for_room(core, room).await;
    core.commands
        .send(Command::SelectRoom(RoomId::from(room)))
        .await
        .unwrap();
}

async fn logout(core: &mut CoreHandle) {
    core.commands.send(Command::Logout).await.unwrap();
    expect_event(core, |e| matches!(e, CoreEvent::LoggedOut)).await;
}

/// Applies timeline diffs of `room_id` to `items` until `done` holds. An
/// `ActionFailed` fails the test.
async fn apply_until(
    core: &mut CoreHandle,
    room_id: &str,
    items: &mut Vec<TimelineItem>,
    done: impl Fn(&[TimelineItem]) -> bool,
) {
    assert!(
        try_apply_until(core, room_id, items, done).await,
        "timed out waiting for the timeline"
    );
}

/// Like [`apply_until`], but says whether `done` held within
/// `common::DEFAULT_TIMEOUT` instead of failing, so the caller can say which
/// wait it was and why.
async fn try_apply_until(
    core: &mut CoreHandle,
    room_id: &str,
    items: &mut Vec<TimelineItem>,
    done: impl Fn(&[TimelineItem]) -> bool,
) -> bool {
    let wait = async {
        let mut reached = done(items);
        while !reached {
            match core.events.recv().await {
                Some(CoreEvent::TimelineDiff { room_id: r, diffs }) if r.as_str() == room_id => {
                    // Every diff of the batch is applied, also after one that
                    // reached `done`, so the list stays the SDK's list.
                    for diff in diffs {
                        ListDiff::apply(&diff, items);
                        reached |= done(items);
                    }
                }
                Some(CoreEvent::ActionFailed { action, error, .. }) => {
                    panic!("action {action:?} failed: {error:?}")
                }
                Some(_) => {}
                None => panic!("event channel closed"),
            }
        }
    };
    tokio::time::timeout(common::DEFAULT_TIMEOUT, wait)
        .await
        .is_ok()
}

/// The plain bodies of the messages, in timeline order.
fn bodies(items: &[TimelineItem]) -> Vec<&str> {
    items
        .iter()
        .filter_map(|i| match &i.kind {
            TimelineItemKind::Message { body, .. } => Some(body.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
#[ignore = "needs local homeserver: docker compose up -d --wait"]
async fn back_pagination_loads_the_whole_room_in_order() {
    const COUNT: usize = 60;
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let room_id = create_room(&alice_raw, &unique_room_name(), None).await;
    let expected: Vec<String> = (1..=COUNT).map(|i| format!("n{i:02}")).collect();
    for body in &expected {
        send_text(&alice_raw, &room_id, body).await;
    }
    let room = room_id.to_string();

    let dir = tempfile::tempdir().unwrap();
    let mut alice = start_core(dir.path(), Arc::new(InMemorySecretStore::new()));
    login_and_run(&mut alice, &env, 1).await;
    open_room(&mut alice, &room).await;

    let mut items: Vec<TimelineItem> = Vec::new();
    let mut last = None;
    let wait = async {
        loop {
            // A request that arrives while a pagination still holds its slot
            // is dropped (the app asks again later), so ask again when quiet.
            let event =
                match tokio::time::timeout(Duration::from_secs(3), alice.events.recv()).await {
                    Ok(Some(event)) => event,
                    Ok(None) => panic!("event channel closed"),
                    Err(_) => {
                        if last == Some(PaginationState::Idle) {
                            alice
                                .commands
                                .send(Command::PaginateBackwards {
                                    room_id: RoomId::from(room.as_str()),
                                })
                                .await
                                .unwrap();
                        }
                        continue;
                    }
                };
            match event {
                CoreEvent::TimelineDiff { room_id: r, diffs } if r.as_str() == room => {
                    for diff in diffs {
                        ListDiff::apply(&diff, &mut items);
                    }
                }
                CoreEvent::Pagination { room_id: r, state } if r.as_str() == room => {
                    last = Some(state);
                    match state {
                        PaginationState::Idle => {
                            alice
                                .commands
                                .send(Command::PaginateBackwards {
                                    room_id: RoomId::from(room.as_str()),
                                })
                                .await
                                .unwrap();
                        }
                        PaginationState::Loading => {}
                        PaginationState::ReachedStart => {
                            // A limited sync can still clear and refill the
                            // list; stop once all messages are in.
                            if bodies(&items).len() == COUNT {
                                break;
                            }
                        }
                    }
                }
                CoreEvent::ActionFailed { action, error, .. } => {
                    panic!("action {action:?} failed: {error:?}")
                }
                _ => {}
            }
            if last == Some(PaginationState::ReachedStart) && bodies(&items).len() == COUNT {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(60), wait)
        .await
        .expect("timed out paginating to the start of the room");

    // The status event and the diff that inserts `TimelineStart` come from
    // different forwarders, so the diff may still be on its way.
    apply_until(&mut alice, &room, &mut items, |items| {
        items
            .iter()
            .any(|i| matches!(i.kind, TimelineItemKind::TimelineStart))
    })
    .await;
    assert!(
        matches!(
            items.first().map(|i| &i.kind),
            Some(TimelineItemKind::TimelineStart)
        ),
        "the start of the room comes first"
    );
    let got = bodies(&items);
    assert_eq!(got, expected.iter().map(String::as_str).collect::<Vec<_>>());
    logout(&mut alice).await;
}

/// Alice and carol in a fresh room, each with a running core (that has the
/// room open, from [`pair`]).
struct Pair {
    room: String,
    alice_raw: matrix_sdk::Client,
    alice_id: String,
    alice: CoreHandle,
    carol: CoreHandle,
    alice_items: Vec<TimelineItem>,
    carol_items: Vec<TimelineItem>,
    room_id: matrix_sdk::ruma::OwnedRoomId,
    _dirs: [tempfile::TempDir; 2],
}

async fn pair() -> Pair {
    let mut p = logged_in_pair().await;
    open_room(&mut p.alice, &p.room).await;
    open_room(&mut p.carol, &p.room).await;
    p
}

/// Like [`pair`], with the room not open yet.
///
/// No test of this file may change a display name: Synapse copies a new name
/// into the member event of every room of the user, in the background, one room
/// after the other. The tests run in parallel with the same users, so the event
/// lands in another test's room at any moment. After that test's message it
/// becomes the newest event there, which the read receipt and the fully-read
/// marker then point to instead of the message (issue #77).
async fn logged_in_pair() -> Pair {
    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let carol_raw = raw_login(3).await;
    let name = unique_room_name();
    let room_id = create_room(&alice_raw, &name, Some(&env.user_id(3))).await;
    carol_raw
        .join_room_by_id(&room_id)
        .await
        .expect("carol joins");
    let room = room_id.to_string();

    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let mut alice = start_core(dirs[0].path(), Arc::new(InMemorySecretStore::new()));
    let mut carol = start_core(dirs[1].path(), Arc::new(InMemorySecretStore::new()));
    login_and_run(&mut alice, &env, 1).await;
    login_and_run(&mut carol, &env, 3).await;
    Pair {
        room,
        alice_raw,
        alice_id: env.user_id(1),
        alice,
        carol,
        alice_items: Vec::new(),
        carol_items: Vec::new(),
        room_id,
        _dirs: dirs,
    }
}

impl Pair {
    async fn finish(mut self) {
        logout(&mut self.alice).await;
        logout(&mut self.carol).await;
    }
}

#[tokio::test]
#[ignore = "needs local homeserver: docker compose up -d --wait"]
async fn a_read_receipt_reaches_the_sender() {
    let mut p = pair().await;
    let carol_id = TestEnv::load().user_id(3);
    alice_hears_carol_type(&mut p).await;
    let read_me = send_text(&p.alice_raw, &p.room_id, "read me").await;
    let has_message = |items: &[TimelineItem]| bodies(items).contains(&"read me");
    assert!(
        try_apply_until(&mut p.carol, &p.room, &mut p.carol_items, has_message).await,
        "carol never saw alice's message"
    );
    assert!(
        try_apply_until(&mut p.alice, &p.room, &mut p.alice_items, has_message).await,
        "alice never saw her own message"
    );

    p.carol
        .commands
        .send(Command::MarkRead {
            room_id: RoomId::from(p.room.as_str()),
            fully_read: false,
        })
        .await
        .unwrap();

    let read_by_carol = |items: &[TimelineItem]| {
        items.iter().rev().find_map(|i| match &i.kind {
            TimelineItemKind::Message { .. } => {
                Some(i.read_by.iter().any(|u| u.as_str() == carol_id))
            }
            _ => None,
        }) == Some(true)
    };
    if !try_apply_until(&mut p.alice, &p.room, &mut p.alice_items, read_by_carol).await {
        // Tell a receipt that was never sent from one alice's sync lost, and
        // from one that a newer event of carol's replaced: the SDK takes her
        // own event as read by her.
        let on_server = read_receipt_on_server(&p.alice_raw, &p.room_id, &carol_id).await;
        let on_later_item = p
            .alice_items
            .iter()
            .rev()
            .take_while(|i| !matches!(i.kind, TimelineItemKind::Message { .. }))
            .any(|i| i.read_by.iter().any(|u| u.as_str() == carol_id));
        let cause = match on_server {
            Some(_) if on_later_item => {
                "alice has carol on a later item, so carol has a newer event in the room"
            }
            Some(event) if event == read_me => {
                "the server has it on the message, so alice's sync did not deliver it"
            }
            Some(_) => "the server has it on another event than the message",
            None => "the server has none from carol in the room, so it was not sent",
        };
        panic!("alice never saw carol's read receipt: {cause}");
    }
    p.finish().await;
}

/// Waits until alice's sync carries the room's typing notices: then it
/// carries its read receipts too (the same rooms of a sliding sync
/// connection get both). Synapse sends the receipts of a room that joins a
/// connection only for the events of that response's timeline
/// (`get_receipts_extension_response` in its
/// `handlers/sliding_sync/extensions.py`), so a receipt sent before the room
/// is in alice's sync can be lost for good. Carol types until
/// alice hears it; each try ends with a false, as in
/// `typing_notices_reach_the_other_user`, because the server tells a change
/// only. Alice's timeline diffs meanwhile are applied, so her list stays the
/// SDK's list.
async fn alice_hears_carol_type(p: &mut Pair) {
    let room = RoomId::from(p.room.as_str());
    let set = |typing| Command::SetTyping {
        room_id: room.clone(),
        typing,
    };
    let tries = (common::DEFAULT_TIMEOUT.as_secs() / 3).max(10);
    for _ in 0..tries {
        p.carol.commands.send(set(true)).await.unwrap();
        let (events, items, room_id) = (&mut p.alice.events, &mut p.alice_items, p.room.as_str());
        let heard = async {
            while let Some(event) = events.recv().await {
                match event {
                    CoreEvent::Typing { room_id: r, users }
                        if r.as_str() == room_id && !users.is_empty() =>
                    {
                        return true;
                    }
                    CoreEvent::TimelineDiff { room_id: r, diffs } if r.as_str() == room_id => {
                        for diff in diffs {
                            ListDiff::apply(&diff, items);
                        }
                    }
                    CoreEvent::ActionFailed { action, error, .. } => {
                        panic!("action {action:?} failed: {error:?}")
                    }
                    _ => {}
                }
            }
            false
        };
        let heard = matches!(
            tokio::time::timeout(Duration::from_secs(3), heard).await,
            Ok(true)
        );
        p.carol.commands.send(set(false)).await.unwrap();
        if heard {
            return;
        }
    }
    panic!("alice never heard carol type, so the room is not in her sync");
}

/// The event `user`'s public read receipt in `room` points to, as the server
/// has it: an initial sync of that room alone carries all of its receipts.
async fn read_receipt_on_server(
    client: &matrix_sdk::Client,
    room: &matrix_sdk::ruma::RoomId,
    user: &str,
) -> Option<matrix_sdk::ruma::OwnedEventId> {
    use matrix_sdk::ruma::api::client::filter::{Filter, FilterDefinition};
    use matrix_sdk::ruma::api::client::sync::sync_events::v3::Request;
    let mut filter = FilterDefinition::default();
    filter.room.rooms = Some(vec![room.to_owned()]);
    filter.room.timeline.limit = Some(1u32.into());
    filter.presence = Filter::ignore_all();
    filter.account_data = Filter::ignore_all();
    let mut request = Request::new();
    request.filter = Some(filter.into());
    let response = client.send(request).await.ok()?;
    let joined = response.rooms.join.get(room)?;
    joined.ephemeral.events.iter().find_map(|raw| {
        let event: serde_json::Value = serde_json::from_str(raw.json().get()).ok()?;
        if event["type"] != "m.receipt" {
            return None;
        }
        let content = event["content"].as_object()?;
        content
            .iter()
            .find(|(_, receipts)| receipts["m.read"].get(user).is_some())
            .and_then(|(event_id, _)| event_id.parse().ok())
    })
}

/// The event alice's fully-read marker of `room` points to, as the server
/// has it (`None` before she has one).
async fn fully_read(
    client: &matrix_sdk::Client,
    room: &matrix_sdk::ruma::RoomId,
) -> Option<String> {
    use matrix_sdk::ruma::api::client::config::get_room_account_data::v3::Request;
    let request = Request::new(
        client.user_id().unwrap().to_owned(),
        room.to_owned(),
        "m.fully_read".into(),
    );
    let response = client.send(request).await.ok()?;
    let content: serde_json::Value =
        serde_json::from_str(response.account_data.json().get()).ok()?;
    content["event_id"].as_str().map(str::to_owned)
}

/// The read marker the app sends when the user moves to another room must
/// reach the server: opening the next room used to abort it with the old
/// room's tasks.
#[tokio::test]
#[ignore = "needs local homeserver: docker compose up -d --wait"]
async fn the_read_marker_moves_although_another_room_opens_at_once() {
    let mut p = pair().await;
    let room = p.room.clone();
    let last = send_text(&p.alice_raw, &p.room_id, "read up to here").await;
    let seen = |items: &[TimelineItem]| {
        items.iter().any(|i| {
            i.event_id
                .as_ref()
                .is_some_and(|e| e.as_str() == last.as_str())
        })
    };
    apply_until(&mut p.alice, &room, &mut p.alice_items, seen).await;
    // As the app does on a room switch: the marker, then the next room (the
    // same one here, which also replaces the selection).
    for command in [
        Command::MoveReadMarker {
            room_id: RoomId::from(room.as_str()),
        },
        Command::SelectRoom(RoomId::from(room.as_str())),
    ] {
        p.alice.commands.send(command).await.unwrap();
    }
    let moved = async {
        while fully_read(&p.alice_raw, &p.room_id).await.as_deref() != Some(last.as_str()) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    if tokio::time::timeout(common::DEFAULT_TIMEOUT, moved)
        .await
        .is_err()
    {
        let cause = match fully_read(&p.alice_raw, &p.room_id).await {
            Some(_) => "the server has it on another event, so the message is not the newest one",
            None => "the server has none, so it was not sent",
        };
        panic!("the fully-read marker never reached the last message: {cause}");
    }
    let _ = &p.carol_items;
    p.finish().await;
}

#[tokio::test]
#[ignore = "needs local homeserver: docker compose up -d --wait"]
async fn typing_notices_reach_the_other_user() {
    let mut p = pair().await;
    let room = p.room.clone();
    let set = |typing| Command::SetTyping {
        room_id: RoomId::from(room.as_str()),
        typing,
    };
    // Carol is told who is typing even before her room opens, so one notice
    // does it. A notice that misses her anyway (her room list does not show the
    // room, and its subscription brings only later changes) is sent again: the
    // server tells a change only, so each try ends with a false before the next
    // true, and the SDK sends that false only within 4 s of the true
    // (`TYPING_NOTICE_TIMEOUT`), so a try waits 3 s.
    let mut typing_users = None;
    let tries = (common::DEFAULT_TIMEOUT.as_secs() / 3).max(10);
    for _ in 0..tries {
        p.alice.commands.send(set(true)).await.unwrap();
        let wait = async {
            while let Some(event) = p.carol.events.recv().await {
                if let CoreEvent::Typing { users, .. } = event
                    && !users.is_empty()
                {
                    return Some(users);
                }
            }
            None
        };
        if let Ok(Some(users)) = tokio::time::timeout(Duration::from_secs(3), wait).await {
            typing_users = Some(users);
            break;
        }
        p.alice.commands.send(set(false)).await.unwrap();
    }
    let users = typing_users.expect("carol never saw alice typing");
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].user_id.as_str(), p.alice_id);

    p.alice.commands.send(set(false)).await.unwrap();
    expect_event(
        &mut p.carol,
        |e| matches!(e, CoreEvent::Typing { users, .. } if users.is_empty()),
    )
    .await;
    // Leave the unused field read.
    let _ = (&p.carol_items, &p.alice_items);
    p.finish().await;
}

/// Issue #19: the server tells carol alice is typing once, before carol opens
/// the room; opening it later must still show alice.
#[tokio::test]
#[ignore = "needs local homeserver: docker compose up -d --wait"]
async fn typing_that_began_before_the_room_opened_is_shown() {
    let mut p = logged_in_pair().await;
    open_room(&mut p.alice, &p.room).await;
    // Synapse sends a room's typing list on a change only, so carol hears of
    // alice only once the room is in her sliding sync window (her room list
    // shows it); a room that comes into it later brings no typing.
    wait_for_room(&mut p.carol, &p.room).await;
    // Alice keeps typing, as a composer does: the SDK sends a notice of 4 s
    // again once 3 s have passed, and the server tells no change meanwhile.
    let commands = p.alice.commands.clone();
    let room_id = RoomId::from(p.room.as_str());
    let keep_typing = tokio::spawn(async move {
        loop {
            let set = Command::SetTyping {
                room_id: room_id.clone(),
                typing: true,
            };
            if commands.send(set).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(3_200)).await;
        }
    });
    // Carol's sync gets the notice while her room is closed (it takes tens of
    // milliseconds locally); opening the room later must still show alice.
    tokio::time::sleep(Duration::from_secs(1)).await;
    p.carol
        .commands
        .send(Command::SelectRoom(RoomId::from(p.room.as_str())))
        .await
        .unwrap();
    let event = expect_event(
        &mut p.carol,
        |e| matches!(e, CoreEvent::Typing { users, .. } if !users.is_empty()),
    )
    .await;
    keep_typing.abort();
    let CoreEvent::Typing { users, .. } = event else {
        unreachable!()
    };
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].user_id.as_str(), p.alice_id);
    p.finish().await;
}

#[tokio::test]
#[ignore = "needs local homeserver: docker compose up -d --wait"]
async fn a_draft_is_kept_per_room_and_cleared_on_request() {
    use twicecat_core::api::{Draft, MentionRef, UserId};

    let env = TestEnv::load();
    let alice_raw = raw_login(1).await;
    let first = create_room(&alice_raw, &unique_room_name(), None)
        .await
        .to_string();
    let second = create_room(&alice_raw, &unique_room_name(), None)
        .await
        .to_string();

    let dir = tempfile::tempdir().unwrap();
    let mut alice = start_core(dir.path(), Arc::new(InMemorySecretStore::new()));
    login_and_run(&mut alice, &env, 1).await;
    // Each waits on a fresh copy of the list, so both are found even when
    // they arrived in the same update.
    wait_for_room(&mut alice, &first).await;
    wait_for_room(&mut alice, &second).await;
    alice
        .commands
        .send(Command::SelectRoom(RoomId::from(first.as_str())))
        .await
        .unwrap();

    let draft = Draft {
        text: twicecat_core::api::MessageText::from("half a thought for @Carol"),
        mentions: vec![MentionRef {
            label: "@Carol".into(),
            user_id: UserId::from(env.user_id(3)),
        }],
        reply_to: None,
    };
    let save = |draft: Option<Draft>| Command::SaveDraft {
        room_id: RoomId::from(first.as_str()),
        draft,
    };
    alice
        .commands
        .send(save(Some(draft.clone())))
        .await
        .unwrap();
    alice
        .commands
        .send(Command::SelectRoom(RoomId::from(second.as_str())))
        .await
        .unwrap();
    alice
        .commands
        .send(Command::SelectRoom(RoomId::from(first.as_str())))
        .await
        .unwrap();
    let loaded = expect_event(
        &mut alice,
        |e| matches!(e, CoreEvent::DraftLoaded { room_id, .. } if room_id.as_str() == first),
    )
    .await;
    let CoreEvent::DraftLoaded { draft: back, .. } = loaded else {
        unreachable!()
    };
    assert_eq!(back, draft);

    // Cleared: reopening the room gives its timeline and no draft.
    alice.commands.send(save(None)).await.unwrap();
    alice
        .commands
        .send(Command::SelectRoom(RoomId::from(first.as_str())))
        .await
        .unwrap();
    let mut saw_reset = false;
    let wait = async {
        loop {
            match alice.events.recv().await {
                Some(CoreEvent::TimelineDiff { room_id, diffs }) if room_id.as_str() == first => {
                    if diffs.iter().any(|d| matches!(d, ListDiff::Reset { .. })) {
                        saw_reset = true;
                    }
                }
                Some(CoreEvent::DraftLoaded { .. }) => panic!("a cleared draft came back"),
                Some(_) => {}
                None => break,
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(3), wait).await;
    assert!(saw_reset, "the room reopened");
    logout(&mut alice).await;
}

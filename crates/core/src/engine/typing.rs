//! Who is typing in each room, kept for the whole session. The server sends a
//! room's typing list only when it changes, often before the room is opened, so
//! a handler registered on selection would miss it (issue #19).

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};

use matrix_sdk::event_handler::EventHandlerDropGuard;
use matrix_sdk::ruma::events::typing::SyncTypingEvent;
use matrix_sdk::ruma::{OwnedRoomId, OwnedUserId, RoomId};
use matrix_sdk::{Client, Room};
use tokio::sync::watch;

type Rooms = Arc<StdMutex<HashMap<OwnedRoomId, watch::Sender<Vec<OwnedUserId>>>>>;

/// Other users only. Start it before the sync so no list passes by.
pub(super) struct TypingWatch {
    rooms: Rooms,
    _guard: EventHandlerDropGuard,
}

impl TypingWatch {
    pub(super) fn start(client: &Client) -> Self {
        let rooms = Rooms::default();
        let own = client.user_id().map(ToOwned::to_owned);
        let handler = client.add_event_handler({
            let rooms = rooms.clone();
            move |event: SyncTypingEvent, room: Room| {
                let (rooms, own) = (rooms.clone(), own.clone());
                async move {
                    let ids = event
                        .content
                        .user_ids
                        .into_iter()
                        .filter(|id| Some(id) != own.as_ref())
                        .collect();
                    sender(&rooms, room.room_id()).send_replace(ids);
                }
            }
        });
        Self {
            rooms,
            _guard: client.event_handler_drop_guard(handler),
        }
    }

    /// The current list, then each change.
    pub(super) fn subscribe(&self, room_id: &RoomId) -> watch::Receiver<Vec<OwnedUserId>> {
        sender(&self.rooms, room_id).subscribe()
    }
}

fn sender(rooms: &Rooms, room_id: &RoomId) -> watch::Sender<Vec<OwnedUserId>> {
    rooms
        .lock()
        .expect("typing watch lock")
        .entry(room_id.to_owned())
        .or_insert_with(|| watch::channel(Vec::new()).0)
        .clone()
}

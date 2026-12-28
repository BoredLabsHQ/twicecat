//! Threads: the second, thread-focused timeline and the routing of item IDs
//! between it and the room's main timeline. Never log message bodies: they are
//! user content.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use matrix_sdk::Room;
use matrix_sdk::ruma::{EventId as RumaEventId, OwnedEventId, OwnedUserId};
use matrix_sdk_ui::timeline::{RoomExt as _, Timeline, TimelineFocus};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::api::{CoreError, CoreEvent, EventId, PaginationState, RoomId};
use crate::engine::{PAGINATION_BATCH, PaginationPermit, forward_timeline, load_quotes};

/// Prefix of the thread timeline's item IDs, which tells the core where an item
/// lives.
pub(crate) const THREAD_ID_PREFIX: &str = "thread:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Main,
    Thread,
}

pub(crate) fn route_item(item_id: &str) -> Route {
    if item_id.starts_with(THREAD_ID_PREFIX) {
        Route::Thread
    } else {
        Route::Main
    }
}

/// Counts the timelines this process built. The SDK numbers a timeline's items
/// from 0, so without this a room or thread opened again would reuse the IDs of
/// its last opening, and the app's caches keyed by item ID (thumbnails, saved
/// files) would give an old item's picture or file to a new item.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn next_generation() -> u64 {
    GENERATION.fetch_add(1, Ordering::Relaxed)
}

/// `{generation}:`, for a room's main timeline being built.
pub(crate) fn main_prefix() -> String {
    format!("{}:", next_generation())
}

/// `thread:{generation}:{root}:`, for a thread timeline being built. The SDK
/// appends a counter, so an ID of one thread, or of an earlier opening of it,
/// never names an item of another.
pub(crate) fn item_prefix(root: &RumaEventId) -> String {
    format!("{THREAD_ID_PREFIX}{}:{root}:", next_generation())
}

/// Whether `item_id` belongs to the thread with this `prefix` (from
/// [`item_prefix`]). Checking the SDK's numeric counter keeps a root that is a
/// prefix of another root's ID, as in room versions 1 and 2, from claiming that
/// root's items.
pub(crate) fn item_in_thread(item_id: &str, prefix: &str) -> bool {
    item_id
        .strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The open thread of the selected room.
pub(crate) struct OpenThread {
    pub(crate) root: OwnedEventId,
    /// Of this opening's item IDs, see [`item_prefix`].
    pub(crate) prefix: String,
    pub(crate) timeline: Arc<Timeline>,
    task: JoinHandle<()>,
    /// Tells the pagination tasks of this thread to end without reporting.
    cancel: watch::Sender<bool>,
    pub(crate) paginating: Arc<AtomicBool>,
}

impl OpenThread {
    /// The receiver sees `true` once the thread is closed or replaced.
    pub(crate) fn cancelled(&self) -> watch::Receiver<bool> {
        self.cancel.subscribe()
    }

    /// The timeline is dropped with `self`, or with the last action task that
    /// still holds it.
    pub(crate) async fn stop(self) {
        self.cancel.send_replace(true);
        self.task.abort();
        let _ = self.task.await;
    }
}

/// Builds the thread-focused timeline of `root` and starts forwarding it as `ThreadDiff`s. The SDK
/// has no status for a thread's pagination: it starts at Idle and `paginate_task` reports the
/// changes.
pub(crate) async fn open(
    room: &Room,
    room_id: &RoomId,
    root: OwnedEventId,
    own: Option<OwnedUserId>,
    events: &mpsc::Sender<CoreEvent>,
) -> Result<OpenThread, CoreError> {
    let prefix = item_prefix(&root);
    let timeline = room
        .timeline_builder()
        .with_focus(TimelineFocus::Thread {
            thread_id: root.clone(),
        })
        .with_internal_id_prefix(prefix.clone())
        .event_filter(crate::timeline::event_filter)
        .build()
        .await
        .map_err(|_| CoreError::Internal("could not open the thread".into()))?;
    let (items, stream) = timeline.subscribe().await;
    let (room_id, event_id) = (room_id.clone(), EventId::from(root.as_str()));
    let idle = CoreEvent::ThreadPagination {
        room_id: room_id.clone(),
        root: event_id.clone(),
        state: PaginationState::Idle,
    };
    let timeline = Arc::new(timeline);
    let forward = forward_timeline(
        items,
        stream,
        events.clone(),
        own,
        move |diffs| CoreEvent::ThreadDiff {
            room_id: room_id.clone(),
            root: event_id.clone(),
            diffs,
        },
        vec![idle],
    );
    let quotes = load_quotes(timeline.clone());
    let task = tokio::spawn(async move {
        tokio::join!(forward, quotes);
    });
    Ok(OpenThread {
        root,
        prefix,
        timeline,
        task,
        cancel: watch::channel(false).0,
        paginating: Arc::new(AtomicBool::new(false)),
    })
}

/// Loads older events of a thread. Dropped while another pagination of it runs:
/// the app asks again when idle. A closed or replaced thread ends it silently,
/// because its root is no longer the app's.
pub(crate) async fn paginate_task(
    timeline: Arc<Timeline>,
    flag: Arc<AtomicBool>,
    events: mpsc::Sender<CoreEvent>,
    room_id: RoomId,
    root: EventId,
    mut cancelled: watch::Receiver<bool>,
) -> Result<(), CoreError> {
    let Some(_permit) = PaginationPermit::try_acquire(&flag) else {
        return Ok(());
    };
    let report = |state| CoreEvent::ThreadPagination {
        room_id: room_id.clone(),
        root: root.clone(),
        state,
    };
    let _ = events.send(report(PaginationState::Loading)).await;
    let result = tokio::select! {
        biased;
        _ = cancelled.wait_for(|closed| *closed) => return Ok(()),
        result = timeline.paginate_backwards(PAGINATION_BATCH) => result,
    };
    let state = match result {
        Ok(true) => PaginationState::ReachedStart,
        _ => PaginationState::Idle,
    };
    let _ = events.send(report(state)).await;
    result
        .map(drop)
        .map_err(|_| CoreError::Internal("older messages could not be loaded".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_prefixes_bind_the_root_and_never_repeat() {
        let root = matrix_sdk::ruma::event_id!("$root:x");
        let (first, again) = (item_prefix(root), item_prefix(root));
        assert!(first.starts_with("thread:") && first.ends_with(":$root:x:"));
        assert_ne!(first, again, "a thread opened again gets new IDs");
        let (main, main_again) = (main_prefix(), main_prefix());
        assert_ne!(main, main_again, "so does a room");
        assert_eq!(route_item(&format!("{main}0")), Route::Main);
        assert_eq!(route_item(&format!("{first}0")), Route::Thread);
    }

    #[test]
    fn item_in_thread_table() {
        let a = "thread:5:$a:";
        let cases = [
            ("thread:5:$a:0", a, true),
            ("thread:5:$a:17", a, true),
            // Another thread's item, same counter.
            ("thread:5:$b:0", a, false),
            ("thread:5:$a:0", "thread:5:$b:", false),
            // The same thread's item from an earlier opening.
            ("thread:4:$a:0", a, false),
            // The old unbound forms are refused.
            ("thread:$a:0", a, false),
            ("thread:0", a, false),
            ("5:0", a, false),
            ("", a, false),
            // No counter, or a counter that is not a number.
            ("thread:5:$a:", a, false),
            ("thread:5:$a:x", a, false),
            ("thread:5:$a:1:2", a, false),
            // A root that is a prefix of another root's ID.
            ("thread:5:$a:x:3", a, false),
            ("thread:5:$a:x:3", "thread:5:$a:x:", true),
            ("thread:5:$a:3", "thread:5:$a:x:", false),
        ];
        for (id, prefix, expected) in cases {
            assert_eq!(item_in_thread(id, prefix), expected, "{id:?} in {prefix}");
        }
    }

    #[test]
    fn route_item_table() {
        let cases = [
            ("thread:0", Route::Thread),
            ("thread:17", Route::Thread),
            ("thread:", Route::Thread),
            ("thread:$root:x:3", Route::Thread),
            ("0", Route::Main),
            ("42", Route::Main),
            ("", Route::Main),
            ("__read_marker", Route::Main),
            // The prefix is case-sensitive and must be at the start.
            ("Thread:1", Route::Main),
            (" thread:1", Route::Main),
            ("x thread:1", Route::Main),
            ("thread", Route::Main),
        ];
        for (id, expected) in cases {
            assert_eq!(route_item(id), expected, "{id:?}");
        }
    }
}

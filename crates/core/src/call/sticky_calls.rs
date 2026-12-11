//! Call notifications and declines in a room's sticky map (MSC4354).
//!
//! Sticky events that the sync's timeline also carries reach the watcher's
//! timeline handler. Those that arrive only in the sticky extension (after
//! a gappy or initial sync, or a late connection) do not, so the watcher
//! also reads them here, on its 2 s recheck.
//!
//! The senders are other users and untrusted, and nothing here may cost
//! more as they send more:
//!
//! - a room's updates are followed through its `subscribe()` channel, a
//!   poll per room per tick, with no copy of the live events (those are
//!   read once when the room is first followed, and again only after
//!   `Lagged` or a closed channel);
//! - of what a tick finds, only notifications keyed by the room call's slot
//!   and declines that are ours or of our notification are kept (decoys with
//!   other keys cannot crowd real rings out), at most [`MAX_PER_KIND`] of
//!   each kind, the newest by the server's timestamp, one notification per
//!   sender; only those are deserialized (the rest is dropped unread);
//! - the caller handles each event once (its `handled` set), and asks the
//!   server for the slot at most once per room per cache lifetime, however
//!   many events come.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use matrix_sdk::Room;
use serde_json::Value;
use tokio::sync::broadcast;

use super::ringing::{self, DECLINE_EVENT, NOTIFICATION_EVENT, SLOT_ID};

/// How many notifications, and how many declines, one room gives per tick.
pub(super) const MAX_PER_KIND: usize = 16;

/// What the selection needs to know of an event, without deserializing it
/// (the SDK gives the sender, the sticky key and the type).
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Meta {
    pub is_decline: bool,
    pub sender: String,
    /// The event's `sticky_key`.
    pub key: String,
    /// The server's `origin_server_ts`, ms since the epoch (0 if unreadable).
    pub ts: u64,
}

/// Picks what is worth reading, at most [`MAX_PER_KIND`] of each kind: our
/// own declines first (a notification we declined must not ring), then the
/// notifications, then the declines of our notification. `meta` is `None` for other event types.
///
/// - A notification must be keyed by the room call's slot (`m.call#ROOM`,
///   which `parse_notification` requires anyway): other keys are decoys that
///   would crowd real rings out of the cap. One per sender.
/// - A decline is ours (`own`: another device of ours declined) or keys our
///   notification `sent`: nothing else is ever acted on.
/// - Of those, the newest by the server's timestamp stay, not the ones that
///   stay sticky longest (the sender chooses the duration), so crowding out
///   a ring takes many accounts.
pub(super) fn select<E>(
    events: Vec<E>,
    meta: impl Fn(&E) -> Option<Meta>,
    own: &str,
    sent: Option<&str>,
    now_ms: u64,
) -> Vec<E> {
    let mut notes = Vec::new();
    let mut declines = Vec::new();
    for e in events {
        let Some(m) = meta(&e) else { continue };
        if !m.is_decline {
            if m.key == SLOT_ID {
                notes.push((m, e));
            }
        } else if m.sender == own || sent == Some(m.key.as_str()) {
            declines.push((m, e));
        }
    }
    // The server's timestamp is the homeserver's word: a malicious one can
    // date events ahead so that they always win, so it is clamped.
    let limit = now_ms.saturating_add(ringing::MAX_SENDER_TS_AHEAD_MS);
    let newest = |list: &mut Vec<(Meta, E)>| {
        list.sort_by_key(|(m, _)| std::cmp::Reverse(m.ts.min(limit)));
        let mut seen = HashSet::new();
        list.retain(|(m, _)| seen.insert((m.sender.clone(), m.key.clone())));
        list.truncate(MAX_PER_KIND);
    };
    newest(&mut notes);
    newest(&mut declines);
    // Our own declines first: a notification of the same batch that we
    // declined must not ring. Declines of our sent notification do not
    // depend on the order.
    let (own_declines, other_declines): (Vec<_>, Vec<_>) =
        declines.into_iter().partition(|(m, _)| m.sender == own);
    own_declines
        .into_iter()
        .chain(notes)
        .chain(other_declines)
        .map(|(_, e)| e)
        .collect()
}

// ---- the room's inbox ----------------------------------------------------

/// Reads what the room's sticky map brought since the last call.
/// It takes the ID of the notification we sent in the room, if any.
type Drain = Box<dyn FnMut(&Room, Option<&str>) -> Vec<Value> + Send>;

/// One inbox per (own user, room): several accounts can live in one process.
type Cache = Mutex<HashMap<(String, String), Arc<Mutex<Drain>>>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// What the selection needs of the SDK's sticky event (a type this crate
/// cannot name: `matrix-sdk-base` is not a dependency).
macro_rules! meta {
    () => {
        |e| {
            let t = e.key.event_type.to_string();
            let is_decline = if t == DECLINE_EVENT {
                true
            } else if t == NOTIFICATION_EVENT {
                false
            } else {
                return None;
            };
            Some(Meta {
                is_decline,
                sender: e.key.sender.to_string(),
                key: e.key.sticky_key.clone(),
                ts: e
                    .raw()
                    .get_field::<u64>("origin_server_ts")
                    .ok()
                    .flatten()
                    .unwrap_or(0),
            })
        }
    };
}

/// Whether a sticky event is a call notification or decline.
macro_rules! is_call_event {
    () => {
        |e| {
            let t = e.key.event_type.to_string();
            t == NOTIFICATION_EVENT || t == DECLINE_EVENT
        }
    };
}

/// The selected, deserialized events (the full event, as the timeline
/// handler gets it).
macro_rules! to_values {
    ($events:expr, $own:expr, $sent:expr) => {
        select($events, meta!(), $own, $sent, super::now_ms())
            .iter()
            .filter_map(|e| e.raw().deserialize_as_unchecked::<Value>().ok())
            .collect::<Vec<Value>>()
    };
}

fn new_inbox(room: &Room, sent: Option<&str>) -> Drain {
    use broadcast::error::TryRecvError;
    // Subscribe first, so that nothing falls between the scan and the
    // first update.
    let mut rx = room.sticky_events().subscribe();
    let mut first: Vec<Value> = {
        let live: Vec<_> = room
            .sticky_events()
            .live()
            .into_iter()
            .filter(is_call_event!())
            .collect();
        to_values!(live, room.own_user_id().as_str(), sent)
    };
    Box::new(move |room: &Room, sent: Option<&str>| {
        let mut found = std::mem::take(&mut first);
        let mut batch = Vec::new();
        let mut rescan = false;
        loop {
            match rx.try_recv() {
                Ok(update) => batch.extend(
                    update
                        .added
                        .into_iter()
                        .chain(update.updated)
                        .filter(is_call_event!()),
                ),
                // Missed updates: a scan is the reconciliation (events
                // already handled are skipped by the caller).
                Err(TryRecvError::Lagged(_)) => rescan = true,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Closed) => {
                    rx = room.sticky_events().subscribe();
                    rescan = true;
                    break;
                }
            }
        }
        if rescan {
            batch = room
                .sticky_events()
                .live()
                .into_iter()
                .filter(is_call_event!())
                .collect();
        }
        if !batch.is_empty() {
            // Both the first scan's events and the batch are capped on
            // their own, so a tick never returns more than two caps.
            found.extend(to_values!(batch, room.own_user_id().as_str(), sent));
        }
        found
    })
}

/// The notifications and declines that came into `room`'s sticky map since
/// the last call, our own declines first, then notifications, and at most [`MAX_PER_KIND`] of each
/// kind (see the module docs).
pub(super) fn take(room: &Room, sent: Option<&str>) -> Vec<Value> {
    let key = (room.own_user_id().to_string(), room.room_id().to_string());
    let Some(known) = cache()
        .lock()
        .ok()
        .and_then(|c| c.get(&key).map(Arc::clone))
    else {
        // Built (a scan) outside the cache's lock; if another read built
        // one meanwhile, theirs stays.
        let built: Arc<Mutex<Drain>> = Arc::new(Mutex::new(new_inbox(room, sent)));
        let Ok(mut cache) = cache().lock() else {
            return Vec::new();
        };
        let inbox = Arc::clone(cache.entry(key).or_insert(built));
        drop(cache);
        return drain(room, &inbox, sent);
    };
    drain(room, &known, sent)
}

fn drain(room: &Room, inbox: &Mutex<Drain>, sent: Option<&str>) -> Vec<Value> {
    match inbox.lock() {
        Ok(mut inbox) => inbox(room, sent),
        Err(_) => Vec::new(),
    }
}

/// Forgets all of `own`'s inboxes (logout).
pub(super) fn forget_user(own: &str) {
    if let Ok(mut cache) = cache().lock() {
        cache.retain(|(user, _), _| user != own);
    }
}

/// Forgets `own`'s inboxes for rooms not in `joined`.
pub(super) fn retain_rooms(own: &str, joined: &BTreeSet<String>) {
    if let Ok(mut cache) = cache().lock() {
        cache.retain(|(user, room), _| user != own || joined.contains(room));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000_000;

    fn note(sender: &str, key: &str, ts: u64) -> Meta {
        Meta {
            is_decline: false,
            sender: sender.into(),
            key: key.into(),
            ts,
        }
    }

    fn decline(sender: &str, key: &str, ts: u64) -> Meta {
        Meta {
            is_decline: true,
            ..note(sender, key, ts)
        }
    }

    fn pick(events: Vec<Meta>, sent: Option<&str>) -> Vec<Meta> {
        select(events, |m| Some(m.clone()), "@me:x", sent, NOW)
    }

    #[test]
    fn decoy_notifications_with_other_keys_do_not_hide_a_real_ring() {
        // One member, 16 decoys with other keys that stay sticky for an hour
        // and are newer, and the real ring.
        let mut events: Vec<Meta> = (0..16)
            .map(|i| note("@evil:x", &format!("decoy{i}"), 2_000 + i))
            .collect();
        events.push(note("@caller:x", SLOT_ID, 1_000));
        assert_eq!(pick(events, None), vec![note("@caller:x", SLOT_ID, 1_000)]);
    }

    #[test]
    fn decoy_declines_do_not_hide_the_decline_of_our_notification() {
        let mut events: Vec<Meta> = (0..16)
            .map(|i| decline("@evil:x", &format!("$decoy{i}"), 2_000 + i))
            .collect();
        events.push(decline("@bob:x", "$mine", 1_000));
        events.push(decline("@me:x", "$ring", 900));
        assert_eq!(
            pick(events, Some("$mine")),
            vec![
                decline("@me:x", "$ring", 900),
                decline("@bob:x", "$mine", 1_000),
            ]
        );
        // With no notification of ours, only our own declines count.
        assert!(pick(vec![decline("@bob:x", "$mine", 1)], None).is_empty());
    }

    #[test]
    fn a_flood_keeps_the_newest_notifications_one_per_sender() {
        let mut events: Vec<Meta> = (0..5000)
            .map(|i| note(&format!("@u{i}:x"), SLOT_ID, 1_000 + i))
            .collect();
        // The same sender again, older: one entry per sender.
        events.push(note("@u4999:x", SLOT_ID, 1));
        let kept = pick(events, None);
        assert_eq!(kept.len(), MAX_PER_KIND);
        assert!(kept.iter().all(|m| m.ts >= 1_000 + 5000 - 16));
        assert!(kept.windows(2).all(|w| w[0].ts >= w[1].ts), "newest first");
    }

    #[test]
    fn one_sender_gives_one_notification_and_other_types_are_ignored() {
        let events = vec![
            note("@a:x", SLOT_ID, 5),
            note("@a:x", SLOT_ID, 9),
            note("@b:x", SLOT_ID, 7),
        ];
        let kept = select(
            events,
            |m| (m.ts != 7).then(|| m.clone()),
            "@me:x",
            None,
            NOW,
        );
        assert_eq!(kept, vec![note("@a:x", SLOT_ID, 9)]);
    }

    #[test]
    fn our_declines_come_first_then_notifications_then_other_declines() {
        let kept = pick(
            vec![
                decline("@bob:x", "$mine", 8),
                decline("@me:x", "$a", 9),
                note("@a:x", SLOT_ID, 1),
                decline("@me:x", "$b", 5),
            ],
            Some("$mine"),
        );
        assert_eq!(
            kept,
            vec![
                decline("@me:x", "$a", 9),
                decline("@me:x", "$b", 5),
                note("@a:x", SLOT_ID, 1),
                decline("@bob:x", "$mine", 8),
            ]
        );
    }

    #[test]
    fn a_future_dated_notification_does_not_outrank_a_real_one() {
        // 16 colluding senders date their events at the end of time; an
        // honest one, dated as late as the clamp allows, still ties with
        // them (the sort is stable, so the earlier one stays).
        let honest = note("@caller:x", SLOT_ID, NOW + ringing::MAX_SENDER_TS_AHEAD_MS);
        let mut events = vec![honest.clone()];
        events.extend((0..16).map(|i| note(&format!("@evil{i}:x"), SLOT_ID, u64::MAX - i)));
        let kept = pick(events, None);
        assert_eq!(kept.len(), MAX_PER_KIND);
        assert!(kept.contains(&honest));
    }
}

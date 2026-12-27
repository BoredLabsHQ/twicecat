//! Calls in every room while logged in: incoming rings (until answered,
//! declined, ended or expired), declines of the rings we sent, and how many
//! devices are in each room's call, for the room list.
//!
//! In encrypted rooms a notification or decline can arrive before its room
//! key: the sync service brings room events and to-device keys on separate
//! connections, and the SDK calls event handlers only once, with whatever it
//! could decrypt then. Recent such events are held for a while and tried
//! again, off the sync path, when their keys arrive. Likewise a notification
//! can be handled before the caller's membership reaches our store; it waits
//! (until it expires) for the membership, and rings then.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use futures_util::StreamExt as _;
use matrix_sdk::event_handler::EventHandlerHandle;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk::ruma::events::room::encrypted::OriginalSyncRoomEncryptedEvent;
use matrix_sdk::ruma::events::{AnySyncMessageLikeEvent, AnySyncStateEvent};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::{Client, Room};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::membership::{CALL_MEMBER_EVENT, Membership, RTC_MEMBER_EVENT};
use super::ringing::{self, Callee, DECLINE_EVENT, NOTIFICATION_EVENT};
use crate::api::{CallMemberView, CoreEvent, MAX_CALL_MEMBERS, RoomId, UserId};
use crate::notifications::clean_line;
use crate::room_list::pick_avatar;
use crate::rooms::MAX_NAME_CHARS;

/// How often rings are checked for expiry and calls for stale memberships.
const RECHECK: Duration = Duration::from_secs(2);

/// The type of an event the SDK could not decrypt.
const ENCRYPTED_EVENT: &str = "m.room.encrypted";
/// How many undecrypted events are held for their keys (the oldest go
/// first), and for how long: a notification older than its longest lifetime
/// cannot ring, and a decline only matters while it does, so older events
/// (history in rooms whose keys this device never had) are not held at all.
const HELD_MAX: usize = 64;
const HELD_FOR_MS: u64 = ringing::MAX_LIFETIME_MS;
/// How many handled notifications and declines are remembered.
const HANDLED_MAX: usize = 1024;

/// A notification being or already handled.
struct Handled {
    expires_ms: u64,
    /// It rang, is waiting to ring, or found us in the call: eviction keeps
    /// it, or a re-delivery would ring again.
    keep: bool,
}

struct Ring {
    event_id: String,
    expires_ms: u64,
    /// A ring (a DM call), not a quiet notification: it plays the ringtone.
    loud: bool,
    /// `SilenceRinging` stopped its ringtone; it still rings.
    silenced: bool,
}

/// A notification for a call whose membership has not reached us yet.
struct Waiting {
    event_id: String,
    caller: String,
    incoming: ringing::Incoming,
}

/// An event that could not be decrypted at sync.
struct Held {
    room_id: OwnedRoomId,
    /// The Megolm session it needs a key for.
    session_id: String,
    event_id: String,
    raw: Raw<OriginalSyncRoomEncryptedEvent>,
    held_at_ms: u64,
}

#[derive(Default)]
struct WatchState {
    /// Rooms ringing us.
    rings: HashMap<String, Ring>,
    /// Notifications waiting for their call's membership, by room.
    waiting: HashMap<String, Waiting>,
    /// Notifications already handled, until they expire: a sync that
    /// starts over (after a restart or an expired position) sends each
    /// room's latest events again, and a ring answered or declined must not
    /// come back.
    handled: HashMap<String, Handled>,
    /// Notifications we declined on any device, by event ID, until they
    /// expire: a decline that arrived before its notification (a gappy sync
    /// brings the notification through the sticky map later) has nothing to
    /// stop then, so the notification must not ring when it comes.
    own_declined: HashMap<String, u64>,
    /// Who declined our notification in each room (told once each, while
    /// that notification stands: a sticky decline stays live for up to an
    /// hour and is read again by every rescan).
    declined: HashMap<String, HashSet<String>>,
    /// Each room's call (devices and people), as last reported.
    calls: HashMap<String, Seen>,
    /// Our own notifications, by room, to tell their declines.
    sent: HashMap<String, String>,
    /// Events waiting for their room keys, oldest first.
    held: Vec<Held>,
    /// Whether a ring should sound: a loud ring not silenced. Updated by
    /// [`WatchState::sync_loud`] after every change to `rings`.
    loud: watch::Sender<bool>,
}

impl WatchState {
    /// Publishes whether a ring should sound now; only a change wakes the
    /// ringtone.
    fn sync_loud(&self) {
        let loud = self.rings.values().any(|r| r.loud && !r.silenced);
        self.loud.send_if_modified(|now| {
            let changed = *now != loud;
            *now = loud;
            changed
        });
    }

    /// Notes that `event_id` is being handled until `expires_ms`; `false` if
    /// it already was. The set is capped at [`HANDLED_MAX`]: when full, the
    /// entry that expires soonest makes room, entries marked by
    /// [`WatchState::keep_handled`] last (a flood of events cannot grow the
    /// set, nor push out a ring that is current or was answered).
    fn mark_handled(&mut self, event_id: &str, expires_ms: u64) -> bool {
        if self.handled.contains_key(event_id) {
            return false;
        }
        if self.handled.len() >= HANDLED_MAX {
            let soonest = self
                .handled
                .iter()
                .min_by_key(|(_, h)| (h.keep, h.expires_ms))
                .map(|(id, _)| id.clone());
            if let Some(id) = soonest {
                self.handled.remove(&id);
            }
        }
        self.handled.insert(
            event_id.to_owned(),
            Handled {
                expires_ms,
                keep: false,
            },
        );
        true
    }

    /// Makes eviction spare `event_id` (a ring, answered or not).
    fn keep_handled(&mut self, event_id: &str) {
        if let Some(h) = self.handled.get_mut(event_id) {
            h.keep = true;
        }
    }

    /// Remembers that we declined notification `target`, until
    /// `expires_ms`; capped like `handled`.
    fn note_own_decline(&mut self, target: &str, expires_ms: u64) {
        if !self.own_declined.contains_key(target) && self.own_declined.len() >= HANDLED_MAX {
            let soonest = self
                .own_declined
                .iter()
                .min_by_key(|(_, expires)| **expires)
                .map(|(id, _)| id.clone());
            if let Some(id) = soonest {
                self.own_declined.remove(&id);
            }
        }
        self.own_declined.insert(target.to_owned(), expires_ms);
    }

    /// Whether we declined notification `event_id`.
    fn has_declined(&self, event_id: &str) -> bool {
        self.own_declined.contains_key(event_id)
    }

    /// Records our decline of `target` (made on another device): remembered
    /// for the notification's life, whether it rings yet or not. Returns
    /// whether it was the room's ring, now removed.
    fn own_decline(&mut self, room_id: &str, target: &str) -> bool {
        let ring = self.rings.get(room_id).filter(|r| r.event_id == target);
        let expires = ring.map_or(now_ms().saturating_add(ringing::MAX_LIFETIME_MS), |r| {
            r.expires_ms
        });
        let ours = ring.is_some();
        self.note_own_decline(target, expires);
        if self
            .waiting
            .get(room_id)
            .is_some_and(|w| w.event_id == target)
        {
            self.waiting.remove(room_id);
        }
        if ours {
            self.remove_ring(room_id);
        }
        ours
    }

    /// Takes the room's waiting notification once its sender is in the call
    /// (`caller_in`; not for someone else's call), or when we joined. It is
    /// returned to ring unless we joined meanwhile, it expired or we
    /// declined it.
    fn take_waiting(
        &mut self,
        room_id: &str,
        joined: bool,
        caller_in: impl Fn(&Waiting) -> bool,
    ) -> Option<Waiting> {
        let settled = joined || self.waiting.get(room_id).is_some_and(caller_in);
        let waiting = settled.then(|| self.waiting.remove(room_id)).flatten()?;
        (!joined && waiting.incoming.expires_ms > now_ms() && !self.has_declined(&waiting.event_id))
            .then_some(waiting)
    }

    /// Sets the notification we sent in `room_id`; another one (or none)
    /// forgets who declined the old one.
    fn set_sent(&mut self, room_id: &str, event_id: Option<String>) {
        match event_id {
            Some(id) => {
                if self.sent.get(room_id) != Some(&id) {
                    self.declined.remove(room_id);
                    self.sent.insert(room_id.to_owned(), id);
                }
            }
            None => {
                self.declined.remove(room_id);
                self.sent.remove(room_id);
            }
        }
    }

    /// Whether `user`'s decline of our notification in `room_id` is news
    /// (not told before). Bounded per room: past [`HANDLED_MAX`] declines
    /// the rest are not told.
    fn first_decline(&mut self, room_id: &str, user: &str) -> bool {
        let seen = self.declined.entry(room_id.to_owned()).or_default();
        seen.len() < HANDLED_MAX && seen.insert(user.to_owned())
    }

    /// Silences the rings sounding now (`SilenceRinging`).
    fn silence(&mut self) {
        for ring in self.rings.values_mut() {
            ring.silenced = true;
        }
        self.sync_loud();
    }

    /// Removes the ring of `room_id`, if any.
    fn remove_ring(&mut self, room_id: &str) -> Option<Ring> {
        let ring = self.rings.remove(room_id);
        self.sync_loud();
        ring
    }
}

type State = Arc<StdMutex<WatchState>>;

/// Watches calls for one session; stop it before the client goes.
pub(crate) struct CallWatch {
    client: Client,
    handlers: Vec<EventHandlerHandle>,
    tasks: [JoinHandle<()>; 2],
    state: State,
}

impl CallWatch {
    pub(crate) fn start(client: &Client, events: mpsc::Sender<CoreEvent>) -> Self {
        let state = State::default();
        let own = client.user_id().map(|u| u.to_string()).unwrap_or_default();
        // Rooms with newly held events, for one more try in the background:
        // their keys may have come since the sync tried.
        let (newly_held, held_rx) = mpsc::unbounded_channel();
        let (s, e, o) = (state.clone(), events.clone(), own.clone());
        let timeline =
            client.add_event_handler(move |ev: Raw<AnySyncMessageLikeEvent>, room: Room| {
                let (state, events, own) = (s.clone(), e.clone(), o.clone());
                let newly_held = newly_held.clone();
                async move {
                    let Ok(event) = ev.deserialize_as::<Value>() else {
                        return;
                    };
                    if event.get("type").and_then(Value::as_str) == Some(ENCRYPTED_EVENT) {
                        if hold(&room, &event, ev.cast_unchecked(), &state) {
                            let _ = newly_held.send(room.room_id().to_owned());
                        }
                    } else {
                        on_event(&room, &event, &own, &state, &events).await;
                    }
                }
            });
        let (s, e, o) = (state.clone(), events.clone(), own.clone());
        let members = client.add_event_handler(move |ev: Raw<AnySyncStateEvent>, room: Room| {
            let (state, events, own) = (s.clone(), e.clone(), o.clone());
            async move {
                let is_member = ev
                    .get_field::<String>("type")
                    .ok()
                    .flatten()
                    .is_some_and(|t| t == CALL_MEMBER_EVENT);
                if is_member {
                    on_members(&room, &own, &state, &events).await;
                }
            }
        });
        let keys = tokio::spawn(retry_held_events(
            client.clone(),
            own.clone(),
            state.clone(),
            events.clone(),
            held_rx,
        ));
        let recheck = tokio::spawn(recheck(client.clone(), own, state.clone(), events));
        Self {
            client: client.clone(),
            handlers: vec![timeline, members],
            tasks: [keys, recheck],
            state,
        }
    }

    /// Stops ringing in `room_id` (answered or declined here); returns the
    /// notification that rang.
    pub(crate) fn take_ring(&self, room_id: &RoomId) -> Option<String> {
        let mut st = self.state.lock().expect("call watch lock");
        st.remove_ring(room_id.as_str()).map(|r| r.event_id)
    }

    /// Whether a ring should sound now, for the ringtone; `false` once the
    /// watch stops.
    pub(crate) fn loud(&self) -> watch::Receiver<bool> {
        self.state.lock().expect("call watch lock").loud.subscribe()
    }

    /// Stops the ringtone of the rings sounding now; they still ring.
    pub(crate) fn silence(&self) {
        self.state.lock().expect("call watch lock").silence();
    }

    /// Remembers the notification we sent for our call in `room_id`
    /// (`None` when the call ends).
    pub(crate) fn set_sent(&self, room_id: &RoomId, event_id: Option<String>) {
        let mut st = self.state.lock().expect("call watch lock");
        st.set_sent(room_id.as_str(), event_id);
    }

    pub(crate) async fn stop(self) {
        // The ringtone ends with the session.
        self.state
            .lock()
            .expect("call watch lock")
            .loud
            .send_replace(false);
        for handle in self.handlers {
            self.client.remove_event_handler(handle);
        }
        for task in self.tasks {
            task.abort();
            let _ = task.await;
        }
    }
}

/// What was last reported for a room's call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Seen {
    count: u32,
    users: Vec<String>,
}

/// The distinct users of `active` (oldest first), at most
/// [`MAX_CALL_MEMBERS`].
fn distinct_users(active: &[Membership]) -> Vec<String> {
    let mut users: Vec<String> = Vec::new();
    for m in active {
        if users.len() >= MAX_CALL_MEMBERS {
            break;
        }
        if !users.contains(&m.user_id) {
            users.push(m.user_id.clone());
        }
    }
    users
}

/// A member as the room list shows them: the name on one clean line (none if
/// nothing is left of it), the avatar only if it is a valid MXC URI.
fn member_view(user: &str, name: Option<&str>, avatar: Option<&str>) -> CallMemberView {
    CallMemberView {
        user_id: UserId::from(user),
        display_name: name
            .map(|n| clean_line(n, MAX_NAME_CHARS))
            .filter(|n| !n.is_empty()),
        avatar: pick_avatar(avatar, false, &[]),
    }
}

/// Whether a room's call changed since `seen`: its device count or its people.
fn changed(seen: Option<&Seen>, now: &Seen) -> bool {
    match seen {
        Some(seen) => seen != now,
        None => *now != Seen::default(),
    }
}

/// The members of `users` from the room's member store.
async fn member_views(room: &Room, users: &[String]) -> Vec<CallMemberView> {
    let mut out = Vec::with_capacity(users.len());
    for user in users {
        let member = match matrix_sdk::ruma::UserId::parse(user) {
            Ok(uid) => room.get_member_no_sync(&uid).await.ok().flatten(),
            Err(_) => None,
        };
        out.push(member_view(
            user,
            member.as_ref().and_then(|m| m.display_name()),
            member
                .as_ref()
                .and_then(|m| m.avatar_url())
                .map(|u| u.as_str()),
        ));
    }
    out
}

fn now_ms() -> u64 {
    super::now_ms()
}

async fn on_event(
    room: &Room,
    event: &Value,
    own: &str,
    state: &State,
    events: &mpsc::Sender<CoreEvent>,
) {
    match event.get("type").and_then(Value::as_str) {
        Some(NOTIFICATION_EVENT) => on_notification(room, event, own, state, events).await,
        Some(DECLINE_EVENT) => on_decline(room, event, own, state, events).await,
        Some(RTC_MEMBER_EVENT) => on_members(room, own, state, events).await,
        _ => {}
    }
}

/// Holds a recent event the sync could not decrypt, until its key arrives;
/// returns whether it was held.
fn hold(
    room: &Room,
    event: &Value,
    raw: Raw<OriginalSyncRoomEncryptedEvent>,
    state: &State,
) -> bool {
    let (Some(event_id), Some(ts), Some(session_id)) = (
        event.get("event_id").and_then(Value::as_str),
        event.get("origin_server_ts").and_then(Value::as_u64),
        event.pointer("/content/session_id").and_then(Value::as_str),
    ) else {
        return false;
    };
    let now = now_ms();
    if now.saturating_sub(ts) >= HELD_FOR_MS {
        return false;
    }
    let mut st = state.lock().expect("call watch lock");
    if st.held.iter().any(|h| h.event_id == event_id) {
        return false;
    }
    if st.held.len() >= HELD_MAX {
        st.held.remove(0);
    }
    st.held.push(Held {
        room_id: room.room_id().to_owned(),
        session_id: session_id.to_owned(),
        event_id: event_id.to_owned(),
        raw,
        held_at_ms: now,
    });
    tracing::debug!(room = %room.room_id(), "event held for its room key");
    true
}

/// Tries again the events held in `room` (those of `sessions` only, if
/// given), and handles those that decrypt. Each is handled once, by
/// whichever try takes it out of the list.
async fn retry_held(
    room: &Room,
    sessions: Option<&[&str]>,
    own: &str,
    state: &State,
    events: &mpsc::Sender<CoreEvent>,
) {
    let held: Vec<(String, Raw<OriginalSyncRoomEncryptedEvent>)> = {
        let st = state.lock().expect("call watch lock");
        st.held
            .iter()
            .filter(|h| h.room_id == room.room_id())
            .filter(|h| sessions.is_none_or(|s| s.contains(&h.session_id.as_str())))
            .map(|h| (h.event_id.clone(), h.raw.clone()))
            .collect()
    };
    for (event_id, raw) in held {
        let Ok(decrypted) = room.decrypt_event(&raw, None).await else {
            continue;
        };
        let Ok(event) = decrypted.raw().deserialize_as::<Value>() else {
            continue;
        };
        if event.get("type").and_then(Value::as_str) == Some(ENCRYPTED_EVENT) {
            // Still no key.
            continue;
        }
        let taken = {
            let mut st = state.lock().expect("call watch lock");
            let before = st.held.len();
            st.held.retain(|h| h.event_id != event_id);
            st.held.len() < before
        };
        if taken {
            tracing::debug!(room = %room.room_id(), user = own, "held event decrypted");
            on_event(room, &event, own, state, events).await;
        }
    }
}

/// Tries the held events again: once just after they are held, then
/// whenever keys arrive for their sessions.
async fn retry_held_events(
    client: Client,
    own: String,
    state: State,
    events: mpsc::Sender<CoreEvent>,
    mut newly_held: mpsc::UnboundedReceiver<OwnedRoomId>,
) {
    loop {
        // None until the Olm machine exists; the stream ends when the SDK
        // recreates it.
        let Some(keys) = client.encryption().room_keys_received_stream().await else {
            tokio::time::sleep(RECHECK).await;
            continue;
        };
        let mut keys = std::pin::pin!(keys);
        loop {
            // Rooms to try, with the sessions whose keys came (None: all).
            let tries: Vec<(OwnedRoomId, Option<Vec<String>>)> = tokio::select! {
                room = newly_held.recv() => match room {
                    Some(room) => vec![(room, None)],
                    None => return,
                },
                update = keys.next() => match update {
                    Some(Ok(infos)) => infos
                        .into_iter()
                        .map(|k| (k.room_id, Some(vec![k.session_id])))
                        .collect(),
                    // Some updates were missed: try everything held.
                    Some(Err(_)) => {
                        let st = state.lock().expect("call watch lock");
                        st.held.iter().map(|h| (h.room_id.clone(), None)).collect()
                    }
                    None => break,
                },
            };
            for (room_id, sessions) in tries {
                let Some(room) = client.get_room(&room_id) else {
                    continue;
                };
                let sessions: Option<Vec<&str>> = sessions
                    .as_ref()
                    .map(|s| s.iter().map(String::as_str).collect());
                retry_held(&room, sessions.as_deref(), &own, &state, &events).await;
            }
        }
    }
}

async fn on_notification(
    room: &Room,
    event: &Value,
    own: &str,
    state: &State,
    events: &mpsc::Sender<CoreEvent>,
) {
    let (Some(sender), Some(event_id), Some(ts), Some(content)) = (
        event.get("sender").and_then(Value::as_str),
        event.get("event_id").and_then(Value::as_str),
        event.get("origin_server_ts").and_then(Value::as_u64),
        event.get("content"),
    ) else {
        return;
    };
    let may_notify = match matrix_sdk::ruma::UserId::parse(sender) {
        Ok(uid) => room
            .power_levels()
            .await
            .is_ok_and(|pl| pl.user_can_trigger_room_notification(&uid)),
        Err(_) => false,
    };
    let rx = Callee {
        own_user: own,
        now_ms: now_ms(),
        sender_may_notify_room: may_notify,
    };
    let Some(incoming) = ringing::parse_notification(sender, ts, content, &rx) else {
        tracing::debug!(room = %room.room_id(), user = own, "call notification not for us or expired");
        return;
    };
    {
        let mut st = state.lock().expect("call watch lock");
        if st.has_declined(event_id) {
            tracing::debug!(room = %room.room_id(), user = own, "call notification declined on another device");
            return;
        }
        if !st.mark_handled(event_id, incoming.expires_ms) {
            tracing::debug!(room = %room.room_id(), user = own, "call notification already handled");
            return;
        }
    }
    // The same slot the sticky memberships are judged by: the store's, or
    // else the server's (sliding sync never delivers it), cached and shared,
    // so a flood of notifications asks the server once, not per event.
    let slot = super::participants::slot_for_call(room).await;
    if !ringing::slot_open(slot.as_ref()) {
        tracing::debug!(room = %room.room_id(), user = own, "call notification for a closed slot");
        return;
    }
    let room_id = room.room_id().as_str();
    let waiting = Waiting {
        event_id: event_id.to_owned(),
        caller: sender.to_owned(),
        incoming,
    };
    let active = super::active_memberships(room).await;
    if active.iter().any(|m| m.user_id == own) {
        // We are already in the call (on any device).
        state
            .lock()
            .expect("call watch lock")
            .keep_handled(event_id);
        return;
    }
    if active.is_empty() {
        // Sent after the caller's membership, but handled before it reached
        // our store: `on_members` rings when it does.
        tracing::debug!(room = %room_id, user = own, "call notification waits for the call's membership");
        let mut st = state.lock().expect("call watch lock");
        st.keep_handled(event_id);
        st.waiting.insert(room_id.to_owned(), waiting);
        return;
    }
    ring(room_id, waiting, own, state, events).await;
}

/// Rings for `waiting` in `room_id`.
async fn ring(
    room_id: &str,
    waiting: Waiting,
    own: &str,
    state: &State,
    events: &mpsc::Sender<CoreEvent>,
) {
    tracing::debug!(room = %room_id, user = own, "call notification rings");
    {
        let mut st = state.lock().expect("call watch lock");
        st.keep_handled(&waiting.event_id);
        st.rings.insert(
            room_id.to_owned(),
            Ring {
                event_id: waiting.event_id,
                expires_ms: waiting.incoming.expires_ms,
                loud: waiting.incoming.ring,
                silenced: false,
            },
        );
        st.sync_loud();
    }
    let _ = events
        .send(CoreEvent::IncomingCall {
            room_id: RoomId::from(room_id),
            caller: UserId::from(waiting.caller.as_str()),
            intent: waiting.incoming.intent,
            ring: waiting.incoming.ring,
        })
        .await;
}

async fn on_decline(
    room: &Room,
    event: &Value,
    own: &str,
    state: &State,
    events: &mpsc::Sender<CoreEvent>,
) {
    let (Some(sender), Some(target)) = (
        event.get("sender").and_then(Value::as_str),
        event
            .get("content")
            .and_then(ringing::declined_notification),
    ) else {
        return;
    };
    let room_id = room.room_id().as_str();
    let out = {
        let mut st = state.lock().expect("call watch lock");
        if sender == own {
            // Declined on another of our devices.
            let ours = st.own_decline(room_id, target);
            ours.then(|| CoreEvent::RingingStopped {
                room_id: RoomId::from(room_id),
            })
        } else if st.sent.get(room_id).map(String::as_str) == Some(target)
            && st.first_decline(room_id, sender)
        {
            Some(CoreEvent::CallDeclined {
                room_id: RoomId::from(room_id),
                user_id: UserId::from(sender),
            })
        } else {
            None
        }
    };
    if let Some(out) = out {
        let _ = events.send(out).await;
    }
}

/// Re-counts a room's call, stops its ring if the call ended or we joined
/// it on any device, and rings for a notification that waited for the call.
async fn on_members(room: &Room, own: &str, state: &State, events: &mpsc::Sender<CoreEvent>) {
    let active = super::active_memberships(room).await;
    let count = u32::try_from(active.len()).unwrap_or(u32::MAX);
    let room_id = room.room_id().as_str();
    let joined = active.iter().any(|m| m.user_id == own);
    let stop_ring = active.is_empty() || joined;
    let now = Seen {
        count,
        users: distinct_users(&active),
    };
    let (call_changed, ring_stopped, now_ringing) = {
        let mut st = state.lock().expect("call watch lock");
        let call_changed = changed(st.calls.get(room_id), &now);
        if count == 0 {
            st.calls.remove(room_id);
        } else {
            st.calls.insert(room_id.to_owned(), now.clone());
        }
        let ring_stopped = stop_ring && st.remove_ring(room_id).is_some();
        let now_ringing = st.take_waiting(room_id, joined, |w| {
            active.iter().any(|m| m.user_id == w.caller)
        });
        (call_changed, ring_stopped, now_ringing)
    };
    if call_changed {
        tracing::debug!(room = %room_id, user = own, count, members = now.users.len(), "call participants");
        let members = member_views(room, &now.users).await;
        let _ = events
            .send(CoreEvent::ActiveCall {
                room_id: RoomId::from(room_id),
                participants: count,
                members,
            })
            .await;
    }
    if ring_stopped {
        let _ = events
            .send(CoreEvent::RingingStopped {
                room_id: RoomId::from(room_id),
            })
            .await;
    }
    if let Some(waiting) = now_ringing {
        ring(room_id, waiting, own, state, events).await;
    }
}

/// Ends expired rings, and re-counts the calls we know of, whose
/// memberships can expire without any new event.
async fn recheck(client: Client, own: String, state: State, events: mpsc::Sender<CoreEvent>) {
    let mut ticker = tokio::time::interval(RECHECK);
    loop {
        ticker.tick().await;
        let now = now_ms();
        let (expired, rooms): (Vec<String>, Vec<String>) = {
            let mut st = state.lock().expect("call watch lock");
            let expired: Vec<String> = st
                .rings
                .iter()
                .filter(|(_, r)| r.expires_ms <= now)
                .map(|(room, _)| room.clone())
                .collect();
            for room in &expired {
                st.remove_ring(room);
            }
            st.held
                .retain(|h| now.saturating_sub(h.held_at_ms) < HELD_FOR_MS);
            st.waiting.retain(|_, w| w.incoming.expires_ms > now);
            st.handled.retain(|_, h| h.expires_ms > now);
            st.own_declined.retain(|_, expires_ms| *expires_ms > now);
            (expired, st.calls.keys().cloned().collect())
        };
        // Rooms with sticky members that no event told us of (sticky events
        // arrive in the sync's own extension, not in the timeline).
        // Each room's sticky memberships are kept up to date from the SDK's
        // updates (expiry included), so this is a look at what is already
        // parsed, not a read of the room's live events.
        let mut rooms = rooms;
        let joined = client.joined_rooms();
        super::sticky::retain_rooms(
            &own,
            &joined.iter().map(|r| r.room_id().to_string()).collect(),
        );
        for room in &joined {
            let id = room.room_id().to_string();
            if super::sticky::has_active(room, now) && !rooms.contains(&id) {
                rooms.push(id);
            }
        }
        for room_id in expired {
            let _ = events
                .send(CoreEvent::RingingStopped {
                    room_id: RoomId::from(room_id.as_str()),
                })
                .await;
        }
        // Notifications and declines that came in the sticky extension only.
        let inboxes = joined.iter().map(|room| {
            let (own, state, events) = (&own, &state, &events);
            async move {
                let sent = state
                    .lock()
                    .expect("call watch lock")
                    .sent
                    .get(room.room_id().as_str())
                    .cloned();
                for event in super::sticky_calls::take(room, sent.as_deref()) {
                    on_event(room, &event, own, state, events).await;
                }
            }
        });
        futures_util::future::join_all(inboxes).await;
        // Concurrently: one room's slow server must not hold up the others
        // (nor the next tick's ring expiry for long).
        let counts = rooms.iter().filter_map(|room_id| {
            let id = matrix_sdk::ruma::OwnedRoomId::try_from(room_id.as_str()).ok()?;
            let room = client.get_room(&id)?;
            let (own, state, events) = (&own, &state, &events);
            Some(async move { on_members(&room, own, state, events).await })
        });
        futures_util::future::join_all(counts).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(loud: bool) -> Ring {
        Ring {
            event_id: "$e".into(),
            expires_ms: u64::MAX,
            loud,
            silenced: false,
        }
    }

    fn add(st: &mut WatchState, room: &str, loud: bool) {
        st.rings.insert(room.into(), ring(loud));
        st.sync_loud();
    }

    fn membership(user: &str, device: &str, joined_ms: u64) -> Membership {
        Membership {
            user_id: user.into(),
            device_id: device.into(),
            member_id: format!("{user}:{device}"),
            backend_identity: format!("{user}:{device}"),
            kind: crate::call::membership::Kind::State,
            livekit_service_url: None,
            focus: None,
            joined_ms,
            expires_ms: u64::MAX / 2,
        }
    }

    #[test]
    fn state_and_sticky_members_are_counted_together() {
        let sticky = |user: &str, device: &str, joined_ms| Membership {
            kind: crate::call::membership::Kind::Sticky,
            ..membership(user, device, joined_ms)
        };
        let active = crate::call::membership::merge_memberships(
            vec![membership("@a:x", "D1", 1)],
            vec![sticky("@a:x", "D2", 2), sticky("@b:x", "D1", 3)],
            None,
            |_| true,
        );
        assert_eq!(distinct_users(&active), ["@a:x", "@b:x"]);
        assert_eq!(active.len(), 3, "one participant per device");
    }

    #[test]
    fn a_user_on_two_devices_is_one_member_and_two_participants() {
        let active = vec![
            membership("@a:x", "D1", 1),
            membership("@b:x", "D1", 2),
            membership("@a:x", "D2", 3),
        ];
        assert_eq!(distinct_users(&active), ["@a:x", "@b:x"], "join order");
        assert_eq!(active.len(), 3, "participants stays the device count");
    }

    #[test]
    fn thirty_users_give_twenty_five_members() {
        let active: Vec<Membership> = (0..30)
            .map(|i| membership(&format!("@u{i}:x"), "D", i))
            .collect();
        let users = distinct_users(&active);
        assert_eq!(users.len(), 25);
        assert_eq!(users[0], "@u0:x");
        assert_eq!(users[24], "@u24:x");
    }

    #[test]
    fn a_member_name_is_cleaned_to_one_line() {
        let m = member_view("@a:x", Some("Al\u{202E}ice\nBob"), None);
        assert_eq!(m.display_name.as_deref(), Some("Alice Bob"));
        let m = member_view("@a:x", Some("\u{202E}\n"), None);
        assert_eq!(m.display_name, None, "nothing left of it");
    }

    #[test]
    fn an_invalid_avatar_is_dropped() {
        assert_eq!(member_view("@a:x", None, Some("not an mxc")).avatar, None);
        assert_eq!(
            member_view("@a:x", None, Some("mxc://x/abc"))
                .avatar
                .as_ref()
                .map(|a| a.as_str()),
            Some("mxc://x/abc")
        );
    }

    #[test]
    fn a_new_set_of_people_with_the_same_count_is_a_change() {
        let one = |u: &str| Seen {
            count: 1,
            users: vec![u.into()],
        };
        assert!(changed(None, &one("@a:x")), "first sight of a call");
        assert!(!changed(Some(&one("@a:x")), &one("@a:x")));
        assert!(changed(Some(&one("@a:x")), &one("@b:x")));
        let two_devices = Seen {
            count: 2,
            users: vec!["@a:x".into()],
        };
        assert!(changed(Some(&one("@a:x")), &two_devices), "count alone");
        assert!(!changed(None, &Seen::default()), "no call, nothing to say");
    }

    fn waiting(event_id: &str) -> Waiting {
        Waiting {
            event_id: event_id.into(),
            caller: "@bob:x".into(),
            incoming: ringing::Incoming {
                ring: true,
                expires_ms: u64::MAX,
                intent: crate::api::CallIntent::Audio,
            },
        }
    }

    #[test]
    fn a_waiting_ring_declined_on_another_device_does_not_ring() {
        let mut st = WatchState::default();
        st.waiting.insert("!r:x".into(), waiting("$n"));
        assert!(!st.own_decline("!r:x", "$n"), "it was not ringing yet");
        assert!(st.take_waiting("!r:x", false, |_| true).is_none());
        assert!(st.waiting.is_empty());
    }

    #[test]
    fn a_decline_of_another_notification_leaves_the_waiting_one() {
        let mut st = WatchState::default();
        st.waiting.insert("!r:x".into(), waiting("$n"));
        st.own_decline("!r:x", "$old");
        let w = st.take_waiting("!r:x", false, |_| true);
        assert_eq!(w.map(|w| w.event_id), Some("$n".into()));
    }

    #[test]
    fn a_waiting_ring_declined_after_being_parked_does_not_ring_even_if_kept() {
        // The decline arrived before the notification was parked.
        let mut st = WatchState::default();
        st.own_decline("!r:x", "$n");
        st.waiting.insert("!r:x".into(), waiting("$n"));
        assert!(st.take_waiting("!r:x", false, |_| true).is_none());
    }

    #[test]
    fn only_a_loud_ring_sounds() {
        let mut st = WatchState::default();
        let rx = st.loud.subscribe();
        assert!(!*rx.borrow());
        add(&mut st, "!group:x", false);
        assert!(!*rx.borrow(), "a quiet notification plays no tone");
        add(&mut st, "!dm:x", true);
        assert!(*rx.borrow());
        st.remove_ring("!group:x");
        assert!(*rx.borrow(), "the DM still rings");
        assert!(st.remove_ring("!dm:x").is_some());
        assert!(!*rx.borrow());
        assert!(st.remove_ring("!dm:x").is_none());
    }

    #[test]
    fn silencing_stops_the_rings_sounding_now_but_not_later_ones() {
        let mut st = WatchState::default();
        let mut rx = st.loud.subscribe();
        add(&mut st, "!a:x", true);
        st.silence();
        assert!(!*rx.borrow_and_update());
        assert!(st.rings.contains_key("!a:x"), "it still rings");
        add(&mut st, "!b:x", true);
        assert!(*rx.borrow_and_update(), "a new ring sounds");
        st.silence();
        assert!(!*rx.borrow_and_update());
    }

    #[test]
    fn an_event_is_handled_once() {
        let mut st = WatchState::default();
        assert!(st.mark_handled("$a", 10));
        assert!(!st.mark_handled("$a", 10));
        assert!(st.mark_handled("$b", 10));
    }

    #[test]
    fn a_flood_of_events_cannot_grow_the_handled_set_for_ever() {
        let mut st = WatchState::default();
        for i in 0..(HANDLED_MAX as u64 * 3) {
            assert!(st.mark_handled(&format!("$e{i}"), 1_000 + i));
            assert!(st.handled.len() <= HANDLED_MAX);
        }
        // The ones that expire last are kept, the soonest go.
        let newest = format!("$e{}", HANDLED_MAX * 3 - 1);
        assert!(!st.mark_handled(&newest, 1));
        assert!(st.mark_handled("$e0", 1_000));
    }

    #[test]
    fn eviction_cannot_re_ring_an_answered_ring() {
        let mut st = WatchState::default();
        // The ring expires soonest of all, and is answered.
        assert!(st.mark_handled("$ring", 1));
        st.keep_handled("$ring");
        for i in 0..(HANDLED_MAX as u64 * 3) {
            st.mark_handled(&format!("$e{i}"), 1_000 + i);
            assert!(st.handled.len() <= HANDLED_MAX);
        }
        assert!(
            !st.mark_handled("$ring", 1),
            "still handled: no second ring"
        );
    }

    #[test]
    fn our_own_decline_is_remembered_until_the_notification_expires() {
        let mut st = WatchState::default();
        assert!(!st.has_declined("$n"));
        st.note_own_decline("$n", 500);
        assert!(st.has_declined("$n"));
        for i in 0..(HANDLED_MAX as u64 * 3) {
            st.note_own_decline(&format!("$d{i}"), 1_000 + i);
            assert!(st.own_declined.len() <= HANDLED_MAX);
        }
        st.own_declined.retain(|_, expires| *expires > 2_000);
        assert!(!st.has_declined("$n"));
    }

    #[test]
    fn a_long_lived_decline_tells_once_while_our_notification_stands() {
        let mut st = WatchState::default();
        st.set_sent("!r:x", Some("$n".into()));
        assert!(st.first_decline("!r:x", "@bob:x"));
        assert!(!st.first_decline("!r:x", "@bob:x"), "a rescan: not again");
        assert!(st.first_decline("!r:x", "@carol:x"));
        st.set_sent("!r:x", Some("$n".into()));
        assert!(!st.first_decline("!r:x", "@bob:x"), "same notification");
        st.set_sent("!r:x", Some("$n2".into()));
        assert!(st.first_decline("!r:x", "@bob:x"), "a new notification");
        st.set_sent("!r:x", None);
        assert!(st.declined.is_empty());
    }

    #[test]
    fn only_a_change_wakes_the_ringtone() {
        let mut st = WatchState::default();
        let mut rx = st.loud.subscribe();
        add(&mut st, "!a:x", true);
        assert!(rx.has_changed().expect("open"));
        rx.borrow_and_update();
        add(&mut st, "!b:x", true);
        assert!(!rx.has_changed().expect("open"), "still loud: no wake-up");
    }
}

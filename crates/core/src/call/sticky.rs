//! The room's sticky `m.rtc.member` memberships (MSC4354), kept parsed.
//!
//! The SDK's `live()` clones every live sticky event of a room (a sender
//! can publish thousands of up to 64 KiB each). So a room is scanned once,
//! at most [`MAX_STICKY_PER_SENDER`] events per sender are deserialized, and
//! afterwards the room's sticky updates are applied one by one: reading the
//! memberships costs a copy of the capped, parsed set, not a scan of the
//! room. A scan is repeated only when updates were missed.
//!
//! The SDK publishes updates after releasing its lock, from several writers,
//! so those of one key can arrive out of order. They are applied by the
//! SDK's own rule: the event that expires last wins. A removal that comes
//! with its tombstone is kept as an entry without membership, so that an
//! older "added" arriving later cannot bring the member back.
//!
//! Encrypted rooms: a sticky event whose room key has not arrived is not in
//! the SDK's map (its type and sticky key are in the encrypted content). In
//! matrix-sdk-base 0.20.0 it is kept aside as pending (`sticky/mod.rs:281`,
//! `park`). A task spawned with the `OlmMachine` (`client.rs:467`,
//! `sticky/decrypt.rs:123`, `run_redecryptor`) decrypts it when a room key
//! for its session arrives (`decrypt.rs:76`, `retry_pending`) and applies it
//! with `ingest` (`decrypt.rs:100`), which publishes it as `added`
//! (`sticky/mod.rs:268`, `363`). So this tracker sees the event through its
//! ordinary subscription when it decrypts, and a late key needs no re-read
//! here. What the SDK does not cover is a key that lands after a sync
//! response's decryption attempt and before its `park`
//! (`response_processors/room/msc4186/extensions.rs:234` and `187`): the
//! redecryptor finds nothing pending (`decrypt.rs:166`) and the event waits
//! for another key of its session. That is the SDK's: it has no public way
//! to retry pending sticky events, and such an event is in neither `live()`
//! nor `unexpired()`, so nothing here can bring it back.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use matrix_sdk::Room;
use tokio::sync::broadcast;

use super::membership::{self, MAX_STICKY_PER_SENDER, Membership, RTC_MEMBER_EVENT, RtcEvent};

/// What the set needs to know of an event, without deserializing it.
pub(super) struct Meta<'a> {
    pub sender: &'a str,
    pub sticky_key: &'a str,
    pub expires_at: u64,
}

/// One sticky key's event: when it stops being sticky, and its membership.
/// An event that is not a join (a `leave`, an invalid one, a tombstone) has
/// none, so it still counts against its sender's quota.
struct Entry {
    expires_at: u64,
    membership: Option<Membership>,
}

/// The parsed sticky memberships, per sender and sticky key.
#[derive(Default)]
pub(super) struct StickySet {
    by_sender: HashMap<String, HashMap<String, Entry>>,
}

impl StickySet {
    /// Replaces the set with `events`, deserializing (through `parse`) at
    /// most [`MAX_STICKY_PER_SENDER`] events of each sender: those that
    /// stay sticky longest.
    pub(super) fn rescan<E>(
        &mut self,
        events: Vec<E>,
        meta: impl for<'a> Fn(&'a E) -> Meta<'a>,
        parse: impl Fn(&E) -> Option<Membership>,
    ) {
        let mut grouped: HashMap<String, Vec<E>> = HashMap::new();
        for event in events {
            grouped
                .entry(meta(&event).sender.to_owned())
                .or_default()
                .push(event);
        }
        self.by_sender = grouped
            .into_iter()
            .map(|(sender, mut events)| {
                events.sort_by(|a, b| {
                    let (a, b) = (meta(a), meta(b));
                    b.expires_at
                        .cmp(&a.expires_at)
                        .then_with(|| a.sticky_key.cmp(b.sticky_key))
                });
                events.truncate(MAX_STICKY_PER_SENDER);
                let keys = events
                    .iter()
                    .map(|e| {
                        let m = meta(e);
                        let entry = Entry {
                            expires_at: m.expires_at,
                            membership: parse(e),
                        };
                        (m.sticky_key.to_owned(), entry)
                    })
                    .collect();
                (sender, keys)
            })
            .collect();
    }

    /// Applies one added or replaced event, or a tombstone (an event that
    /// removed the key's live one: pass a `parse` that gives `None`). An
    /// event that expires before the one we have for its key is older: it is
    /// ignored, without being deserialized. A new key of a sender that has
    /// its quota of keys is dropped likewise (unless one of the sender's keys
    /// is not a join: it makes room).
    pub(super) fn upsert<E>(
        &mut self,
        event: &E,
        meta: impl for<'a> Fn(&'a E) -> Meta<'a>,
        parse: impl Fn(&E) -> Option<Membership>,
    ) {
        let m = meta(event);
        let keys = self.by_sender.entry(m.sender.to_owned()).or_default();
        if keys
            .get(m.sticky_key)
            .is_some_and(|known| m.expires_at < known.expires_at)
        {
            return;
        }
        if !keys.contains_key(m.sticky_key) && keys.len() >= MAX_STICKY_PER_SENDER {
            let spare = keys
                .iter()
                .find(|(_, v)| v.membership.is_none())
                .map(|(k, _)| k.clone());
            match spare {
                Some(key) => {
                    keys.remove(&key);
                }
                None => return,
            }
        }
        let entry = Entry {
            expires_at: m.expires_at,
            membership: parse(event),
        };
        keys.insert(m.sticky_key.to_owned(), entry);
    }

    /// Drops the events that stopped being sticky by `now` (ms). The SDK
    /// does publish their expiry, but late or out of order with the update
    /// of the key's next event; an expiry is not applied by itself (it could
    /// remove that next event), this is.
    pub(super) fn prune(&mut self, now: u64) {
        self.by_sender.retain(|_, keys| {
            keys.retain(|_, e| e.expires_at > now);
            !keys.is_empty()
        });
    }

    /// Whether any membership is active at `now`.
    pub(super) fn any_active(&self, now: u64) -> bool {
        self.joins().any(|m| m.is_active(now))
    }

    fn joins(&self) -> impl Iterator<Item = &Membership> {
        self.by_sender
            .values()
            .flat_map(|keys| keys.values().filter_map(|e| e.membership.as_ref()))
    }

    /// The joins, in no order and uncapped as a whole (the per-sender
    /// quota holds): the cap on the total is `merge_memberships`', after
    /// the room's filters.
    pub(super) fn memberships(&self) -> Vec<Membership> {
        self.joins().cloned().collect()
    }
}

// ---- locks ----------------------------------------------------------------

/// Locks a cache map. A panic while it was held leaves the map usable (no
/// call into the SDK runs under it), so the poison is ignored.
pub(super) fn lock_map<T>(map: &Mutex<T>) -> MutexGuard<'_, T> {
    map.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Locks one room's entry. A panic during a refresh may have consumed SDK
/// updates that were never applied, so a poisoned entry is replaced by a
/// newly built one (a fresh scan) and its poison is cleared.
pub(super) fn lock_or_rebuild<T>(entry: &Mutex<T>, build: impl FnOnce() -> T) -> MutexGuard<'_, T> {
    entry.lock().unwrap_or_else(|poisoned| {
        tracing::warn!("rebuilding a room's sticky call state after a panic");
        let mut guard = poisoned.into_inner();
        *guard = build();
        entry.clear_poison();
        guard
    })
}

// ---- the room's tracker --------------------------------------------------

/// Applies what the room's sticky updates brought since the last call.
type Refresh = Box<dyn FnMut(&Room, &mut StickySet) + Send>;

struct Tracker {
    refresh: Refresh,
    set: StickySet,
}

/// The accessors the set needs, for the SDK's sticky event (a type this
/// crate cannot name: `matrix-sdk-base` is not a dependency).
macro_rules! meta {
    () => {
        |e| Meta {
            sender: e.key.sender.as_str(),
            sticky_key: e.key.sticky_key.as_str(),
            expires_at: u64::from(e.expires_at.0),
        }
    };
}

/// Deserializes only the fields we read.
macro_rules! parse {
    () => {
        |e| {
            let event: RtcEvent = e.raw().deserialize_as_unchecked().ok()?;
            membership::parse_rtc(
                e.key.sender.as_str(),
                e.event_id.as_str(),
                u64::from(e.expires_at.0),
                &event,
            )
        }
    };
}

fn is_rtc(t: &matrix_sdk::ruma::events::TimelineEventType) -> bool {
    t.to_string() == RTC_MEMBER_EVENT
}

/// Reads the room's live sticky events into `set`.
fn rescan(room: &Room, set: &mut StickySet) {
    let events: Vec<_> = room
        .sticky_events()
        .live()
        .into_iter()
        .filter(|e| is_rtc(&e.key.event_type))
        .collect();
    set.rescan(events, meta!(), parse!());
}

fn new_tracker(room: &Room) -> Tracker {
    use broadcast::error::TryRecvError;
    // Subscribe first, so that nothing falls between the scan and the
    // first update.
    let mut rx = room.sticky_events().subscribe();
    let mut set = StickySet::default();
    rescan(room, &mut set);
    let refresh = move |room: &Room, set: &mut StickySet| {
        let mut rescan_all = false;
        loop {
            match rx.try_recv() {
                Ok(update) => {
                    for e in update
                        .added
                        .iter()
                        .chain(&update.updated)
                        .filter(|e| is_rtc(&e.key.event_type))
                    {
                        set.upsert(e, meta!(), parse!());
                    }
                    for r in update.removed.iter().filter(|r| is_rtc(&r.key.event_type)) {
                        // A replaced event comes with its tombstone (the
                        // empty event that replaced it): kept as an entry
                        // without membership, so that an older "added"
                        // arriving late cannot bring the member back. An
                        // expired one comes with none (and may be late for
                        // a newer event of its key): the prune applies it,
                        // against the entry's own expiry. A room we left
                        // loses its tracker (`retain_rooms`).
                        if let Some(tombstone) = &r.tombstone {
                            set.upsert(tombstone, meta!(), |_| None);
                        }
                    }
                }
                // Missed updates: a scan is the reconciliation.
                Err(TryRecvError::Lagged(_)) => rescan_all = true,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Closed) => {
                    rx = room.sticky_events().subscribe();
                    rescan_all = true;
                    break;
                }
            }
        }
        if rescan_all {
            rescan(room, set);
        }
        set.prune(super::now_ms());
    };
    Tracker {
        refresh: Box::new(refresh),
        set,
    }
}

/// One tracker per (own user, room): several accounts can live in one
/// process.
type Cache = Mutex<HashMap<(String, String), Arc<Mutex<Tracker>>>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Brings the room's set up to date and reads it.
fn with_set<T>(room: &Room, read: impl FnOnce(&StickySet) -> T) -> T {
    let key = (room.own_user_id().to_string(), room.room_id().to_string());
    let known = lock_map(cache()).get(&key).map(Arc::clone);
    let tracker = match known {
        Some(tracker) => tracker,
        None => {
            // Built (a scan and parsing) outside the cache's lock, which
            // every room's read takes; if another read built one meanwhile,
            // theirs stays.
            let built = Arc::new(Mutex::new(new_tracker(room)));
            Arc::clone(lock_map(cache()).entry(key).or_insert(built))
        }
    };
    let mut guard = lock_or_rebuild(&tracker, || new_tracker(room));
    let Tracker { refresh, set } = &mut *guard;
    refresh(room, set);
    read(set)
}

/// The room's live sticky memberships, active or not (see
/// [`StickySet::memberships`]).
pub(super) fn memberships(room: &Room) -> Vec<Membership> {
    with_set(room, StickySet::memberships)
}

/// Whether the room has an active sticky membership at `now`.
pub(super) fn has_active(room: &Room, now: u64) -> bool {
    with_set(room, |set| set.any_active(now))
}

/// Forgets all of `own`'s trackers (logout).
pub(super) fn forget_user(own: &str) {
    lock_map(cache()).retain(|(user, _), _| user != own);
    super::sticky_calls::forget_user(own);
}

/// Forgets `own`'s trackers for rooms not in `joined`.
pub(super) fn retain_rooms(own: &str, joined: &BTreeSet<String>) {
    lock_map(cache()).retain(|(user, room), _| user != own || joined.contains(room));
    super::sticky_calls::retain_rooms(own, joined);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// (sender, sticky key, expires_at)
    type Ev = (&'static str, String, u64);

    fn meta(e: &Ev) -> Meta<'_> {
        Meta {
            sender: e.0,
            sticky_key: &e.1,
            expires_at: e.2,
        }
    }

    fn join(e: &Ev) -> Membership {
        Membership {
            kind: membership::Kind::Sticky,
            user_id: e.0.to_owned(),
            device_id: e.1.clone(),
            member_id: format!("{}:{}", e.0, e.1),
            backend_identity: format!("{}:{}", e.0, e.1),
            livekit_service_url: Some("https://sfu".into()),
            focus: Some(membership::FocusSelection::MultiSfu),
            joined_ms: 10,
            expires_ms: e.2,
        }
    }

    fn ev(sender: &'static str, key: &str, expires_at: u64) -> Ev {
        (sender, key.to_owned(), expires_at)
    }

    #[test]
    fn a_flood_from_one_sender_is_capped_before_any_deserializing() {
        let mut events: Vec<Ev> = (0..5000)
            .map(|i| ev("@flood:x", &format!("k{i}"), 1_000 + i))
            .collect();
        events.push(ev("@ok:x", "d", 5));
        let parsed = Cell::new(0usize);
        let mut set = StickySet::default();
        set.rescan(events, meta, |e| {
            parsed.set(parsed.get() + 1);
            Some(join(e))
        });
        assert_eq!(parsed.get(), MAX_STICKY_PER_SENDER + 1);
        let got = set.memberships();
        assert_eq!(
            got.iter().filter(|m| m.user_id == "@flood:x").count(),
            MAX_STICKY_PER_SENDER
        );
        assert!(got.iter().any(|m| m.user_id == "@ok:x"));
        // The ones that stay sticky longest.
        assert!(got.iter().any(|m| m.device_id == "k4999"));
        assert!(!got.iter().any(|m| m.device_id == "k0"));
    }

    #[test]
    fn updates_follow_the_quota_and_free_it_on_removal() {
        let mut set = StickySet::default();
        let parsed = Cell::new(0usize);
        let parse = |e: &Ev| {
            parsed.set(parsed.get() + 1);
            Some(join(e))
        };
        for i in 0..MAX_STICKY_PER_SENDER {
            set.upsert(&ev("@a:x", &format!("k{i}"), 100), meta, parse);
        }
        assert_eq!(parsed.get(), MAX_STICKY_PER_SENDER);
        set.upsert(&ev("@a:x", "extra", 100), meta, parse);
        assert_eq!(parsed.get(), MAX_STICKY_PER_SENDER, "not even parsed");
        assert!(!set.memberships().iter().any(|m| m.device_id == "extra"));
        // Replacing a key we have is not a new key.
        set.upsert(&ev("@a:x", "k0", 200), meta, parse);
        assert_eq!(parsed.get(), MAX_STICKY_PER_SENDER + 1);
        // A tombstone is not a join: it makes room.
        set.upsert(&ev("@a:x", "k1", 100), meta, |_| None);
        set.upsert(&ev("@a:x", "extra", 100), meta, parse);
        assert!(set.memberships().iter().any(|m| m.device_id == "extra"));
        // Another sender is not affected by this one's quota.
        set.upsert(&ev("@b:x", "k0", 100), meta, parse);
        assert!(set.memberships().iter().any(|m| m.user_id == "@b:x"));
    }

    #[test]
    fn a_key_that_is_not_a_join_makes_room_for_one_that_is() {
        let mut set = StickySet::default();
        let leave = |_: &Ev| None;
        for i in 0..MAX_STICKY_PER_SENDER {
            set.upsert(&ev("@a:x", &format!("old{i}"), 100), meta, leave);
        }
        assert!(set.memberships().is_empty());
        set.upsert(&ev("@a:x", "new", 100), meta, |e| Some(join(e)));
        assert_eq!(set.memberships().len(), 1);
    }

    #[test]
    fn an_update_replaces_a_join_by_a_leave() {
        let mut set = StickySet::default();
        set.upsert(&ev("@a:x", "k", 100), meta, |e| Some(join(e)));
        assert!(set.any_active(50));
        set.upsert(&ev("@a:x", "k", 100), meta, |_| None);
        assert!(set.memberships().is_empty());
        assert!(!set.any_active(50));
    }

    #[test]
    fn activity_follows_expiry() {
        let mut set = StickySet::default();
        for i in 0..300 {
            let user: &'static str = Box::leak(format!("@u{i:04}:x").into_boxed_str());
            set.upsert(&ev(user, "d", 1_000), meta, |e| Some(join(e)));
        }
        // The total is capped by the merge, after the room's filters.
        assert_eq!(set.memberships().len(), 300);
        assert!(set.any_active(10));
        assert!(!set.any_active(1_000_000));
    }

    #[test]
    fn an_older_update_that_arrives_late_does_not_overwrite() {
        let mut set = StickySet::default();
        let renewed = |e: &Ev| {
            Some(Membership {
                joined_ms: 77,
                ..join(e)
            })
        };
        set.upsert(&ev("@a:x", "k", 200), meta, renewed);
        let parsed = Cell::new(false);
        set.upsert(&ev("@a:x", "k", 100), meta, |e| {
            parsed.set(true);
            Some(join(e))
        });
        assert!(!parsed.get(), "not even parsed");
        let got = set.memberships();
        assert_eq!(
            (got.len(), got[0].joined_ms, got[0].expires_ms),
            (1, 77, 200)
        );
        // A newer one still replaces it.
        set.upsert(&ev("@a:x", "k", 300), meta, |e| Some(join(e)));
        assert_eq!(set.memberships()[0].expires_ms, 300);
    }

    #[test]
    fn a_late_add_after_a_tombstone_does_not_bring_the_member_back() {
        let mut set = StickySet::default();
        // The leave (a tombstone, expiring at 200) is applied first; the
        // join it replaced (expiring at 150) is delivered after.
        set.upsert(&ev("@a:x", "k", 200), meta, |_| None);
        set.upsert(&ev("@a:x", "k", 150), meta, |e| Some(join(e)));
        assert!(set.memberships().is_empty());
        assert!(!set.any_active(10));
        // A join after the leave (it expires later) is a new membership.
        set.upsert(&ev("@a:x", "k", 250), meta, |e| Some(join(e)));
        assert_eq!(set.memberships().len(), 1);
        // The tombstone goes with its expiry.
        set.upsert(&ev("@b:x", "k", 200), meta, |_| None);
        set.prune(300);
        assert!(!set.by_sender.contains_key("@b:x"));
    }

    #[test]
    fn expired_entries_are_dropped_by_the_prune() {
        let mut set = StickySet::default();
        set.upsert(&ev("@a:x", "gone", 100), meta, |e| Some(join(e)));
        set.upsert(&ev("@a:x", "left", 100), meta, |_| None);
        set.upsert(&ev("@b:x", "stays", 1_000), meta, |e| Some(join(e)));
        set.prune(500);
        let got = set.memberships();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].user_id, "@b:x");
        // The quota of a sender is freed too.
        assert!(!set.by_sender.contains_key("@a:x"));
    }

    /// Poisons `mutex`: a thread panics while it holds the lock.
    fn poison<T: Send>(mutex: &Mutex<T>) {
        std::thread::scope(|s| {
            let holder = s.spawn(|| {
                let _guard = mutex.lock().unwrap();
                panic!("poisoning the lock");
            });
            assert!(holder.join().is_err());
        });
        assert!(mutex.is_poisoned());
    }

    #[test]
    fn a_poisoned_entry_is_rebuilt_once() {
        let entry = Mutex::new("stale");
        poison(&entry);
        let built = Cell::new(0);
        let build = || {
            built.set(built.get() + 1);
            "rebuilt"
        };
        assert_eq!(*lock_or_rebuild(&entry, build), "rebuilt");
        assert!(!entry.is_poisoned());
        assert_eq!(*lock_or_rebuild(&entry, build), "rebuilt");
        assert_eq!(built.get(), 1, "not rebuilt again");
    }

    #[test]
    fn a_poisoned_cache_keeps_its_other_entries() {
        let tracker = || {
            Arc::new(Mutex::new(Tracker {
                refresh: Box::new(|_, _| {}),
                set: StickySet::default(),
            }))
        };
        let key = |user: &str| (user.to_owned(), "!r:x".to_owned());
        for user in ["@gone:poison", "@kept:poison"] {
            lock_map(cache()).insert(key(user), tracker());
        }
        poison(cache());
        forget_user("@gone:poison");
        let cache = lock_map(cache());
        assert!(!cache.contains_key(&key("@gone:poison")));
        assert!(cache.contains_key(&key("@kept:poison")));
    }
}

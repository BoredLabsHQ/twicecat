//! The bridge between Iced and the core, which runs on its own tokio runtime:
//! commands go down a channel without blocking, events come back as a
//! [`Subscription`].

use std::hash::{Hash, Hasher};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::Subscription;
use iced::Task;
use iced::futures::{Stream, stream};
use tokio::runtime::{Builder, Handle, Runtime};
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TrySendError;
use twicecat_core::api::{Command, CoreEvent};
use twicecat_core::secrets::SecretStore;
use twicecat_core::{Core, CoreConfig};

use crate::state::Message;

const RUNTIME_SHUTDOWN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub enum BridgeEvent {
    /// Boxed: some events are large.
    Core(Box<CoreEvent>),
    /// The core's event channel closed (after `Shutdown`).
    Closed,
}

/// Holds the core's event receiver until the subscription takes it. All clones
/// share one receiver and hash alike, so Iced sees a single subscription.
#[derive(Clone, Debug)]
pub struct EventsSlot {
    receiver: Arc<Mutex<Option<mpsc::Receiver<CoreEvent>>>>,
    levels: Arc<AtomicBool>,
}

impl EventsSlot {
    pub fn new(events: mpsc::Receiver<CoreEvent>) -> Self {
        Self {
            receiver: Arc::new(Mutex::new(Some(events))),
            levels: Arc::default(),
        }
    }

    /// Whether microphone levels are passed on; off at first. They come 20 times a second during
    /// a call, and each message to iced builds and draws the whole window again.
    pub fn pass_levels(&self, on: bool) {
        self.levels.store(on, Ordering::Relaxed);
    }

    fn passes(&self, event: &CoreEvent) -> bool {
        !matches!(event, CoreEvent::InputLevel(_)) || self.levels.load(Ordering::Relaxed)
    }

    /// `None` if it was already taken. A poisoned lock is fine: the `Option` inside
    /// is still valid.
    fn take(&self) -> Option<mpsc::Receiver<CoreEvent>> {
        crate::locks::unpoisoned(self.receiver.lock()).take()
    }
}

impl Hash for EventsSlot {
    fn hash<H: Hasher>(&self, state: &mut H) {
        "twicecat-core-events".hash(state);
    }
}

/// Every event in order (levels: see [`EventsSlot::pass_levels`]), then one
/// [`BridgeEvent::Closed`]. The first call takes the receiver; a later call on
/// the same slot yields an empty stream.
pub fn events_stream(slot: &EventsSlot) -> impl Stream<Item = BridgeEvent> + use<> {
    let state = slot.take().map(|receiver| (receiver, slot.clone()));
    stream::unfold(state, |state| async move {
        let (mut receiver, slot) = state?;
        loop {
            match receiver.recv().await {
                Some(event) if !slot.passes(&event) => {}
                Some(event) => {
                    let event = BridgeEvent::Core(Box::new(event));
                    return Some((event, Some((receiver, slot))));
                }
                None => return Some((BridgeEvent::Closed, None)),
            }
        }
    })
}

pub fn events_subscription(slot: EventsSlot) -> Subscription<Message> {
    Subscription::run_with(slot, events_stream).map(|event| match event {
        BridgeEvent::Core(event) => Message::Core(event),
        BridgeEvent::Closed => Message::CoreClosed,
    })
}

/// A command that did not fit in the channel yet.
#[derive(Debug)]
pub struct Pending {
    commands: mpsc::Sender<Command>,
    // Boxed: `Command` is large, and this is the `Err` of `try_send`.
    command: Box<Command>,
}

impl Pending {
    /// Waits for room in the channel. An error means the core is gone, so there is
    /// nobody to tell.
    pub async fn deliver(self) {
        let _ = self.commands.send(*self.command).await;
    }

    pub fn into_task(self) -> Task<Message> {
        Task::future(self.deliver()).discard()
    }
}

/// A full channel gives the command back as a [`Pending`] to deliver later; a
/// closed one drops it.
pub fn try_send(commands: &mpsc::Sender<Command>, command: Command) -> Result<(), Pending> {
    match commands.try_send(command) {
        Ok(()) | Err(TrySendError::Closed(_)) => Ok(()),
        Err(TrySendError::Full(command)) => Err(Pending {
            commands: commands.clone(),
            command: Box::new(command),
        }),
    }
}

#[derive(Debug)]
pub struct Bridge {
    commands: mpsc::Sender<Command>,
    handle: Handle,
    runtime: Option<Runtime>,
}

impl Bridge {
    pub fn start(
        config: CoreConfig,
        secrets: Arc<dyn SecretStore>,
    ) -> io::Result<(Self, EventsSlot)> {
        let runtime = Builder::new_multi_thread()
            .enable_all()
            .thread_name("twicecat-core")
            .build()?;
        let core = {
            let _guard = runtime.enter();
            Core::start(config, secrets)
        };
        let bridge = Self {
            commands: core.commands,
            handle: runtime.handle().clone(),
            runtime: Some(runtime),
        };
        Ok((bridge, EventsSlot::new(core.events)))
    }

    /// `None` when queued; a full channel gives a task that queues it later.
    pub fn send(&self, command: Command) -> Option<Task<Message>> {
        try_send(&self.commands, command)
            .err()
            .map(Pending::into_task)
    }

    pub fn command_sender(&self) -> mpsc::Sender<Command> {
        self.commands.clone()
    }

    pub fn runtime(&self) -> Handle {
        self.handle.clone()
    }

    /// Yields `message` after `after`. The timer runs on the core's runtime and
    /// ends either way (done, or runtime gone).
    pub fn timer(&self, after: Duration, message: Message) -> Task<Message> {
        let timer = spawn_timer(&self.handle, after);
        Task::future(async move {
            let _ = timer.await;
            message
        })
    }
}

/// The `sleep` future is created inside the spawned task, because creating it
/// needs a runtime context, which the calling (UI) thread does not have.
fn spawn_timer(handle: &Handle, after: Duration) -> tokio::task::JoinHandle<()> {
    handle.spawn(async move { tokio::time::sleep(after).await })
}

impl Drop for Bridge {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(RUNTIME_SHUTDOWN);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use iced::futures::StreamExt as _;
    use twicecat_core::api::SyncState;

    use super::*;

    fn slot_with(events: Vec<CoreEvent>) -> EventsSlot {
        let (tx, rx) = mpsc::channel(events.len().max(1));
        for event in events {
            tx.try_send(event).expect("channel has room");
        }
        EventsSlot::new(rx)
    }

    fn collect(slot: &EventsSlot) -> Vec<BridgeEvent> {
        iced::futures::executor::block_on(events_stream(slot).collect())
    }

    #[test]
    fn stream_yields_events_in_order_then_closed() {
        let slot = slot_with(vec![
            CoreEvent::NoSession,
            CoreEvent::SyncState(SyncState::Running),
        ]);
        let got = collect(&slot);
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(matches!(&got[0], BridgeEvent::Core(e) if matches!(**e, CoreEvent::NoSession)));
        assert!(matches!(
            &got[1],
            BridgeEvent::Core(e) if matches!(**e, CoreEvent::SyncState(SyncState::Running))
        ));
        assert!(matches!(got[2], BridgeEvent::Closed));
    }

    #[test]
    fn second_build_yields_an_empty_stream() {
        let slot = slot_with(vec![CoreEvent::NoSession]);
        assert_eq!(collect(&slot).len(), 2);
        assert!(collect(&slot).is_empty());
        // A clone shares the same (taken) receiver.
        assert!(collect(&slot.clone()).is_empty());
    }

    #[test]
    fn levels_pass_only_while_asked_for() {
        use twicecat_core::api::InputLevel;
        let level = || {
            CoreEvent::InputLevel(InputLevel {
                rms_db: -30.0,
                peak_db: -12.0,
                transmitting: true,
            })
        };
        let slot = slot_with(vec![level(), CoreEvent::NoSession, level()]);
        let got = collect(&slot);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(matches!(&got[0], BridgeEvent::Core(e) if matches!(**e, CoreEvent::NoSession)));

        let slot = slot_with(vec![level(), CoreEvent::NoSession]);
        slot.pass_levels(true);
        assert_eq!(collect(&slot).len(), 3);
    }

    #[test]
    fn slots_hash_alike() {
        use std::hash::{BuildHasher, RandomState};
        let state = RandomState::new();
        let a = slot_with(vec![]);
        let b = slot_with(vec![CoreEvent::NoSession]);
        assert_eq!(state.hash_one(&a), state.hash_one(&b));
    }

    #[test]
    fn full_channel_gives_the_command_back_and_delivers_later() {
        let (tx, mut rx) = mpsc::channel(1);
        assert!(try_send(&tx, Command::RestoreSession).is_ok());
        let started = Instant::now();
        let pending = try_send(&tx, Command::Shutdown).expect_err("channel is full");
        // A full sink must not block (it would hang for ever); 5 s only guards that.
        assert!(started.elapsed() < Duration::from_secs(5));
        let first = rx.try_recv().expect("first command");
        assert!(matches!(first, Command::RestoreSession));
        iced::futures::executor::block_on(pending.deliver());
        assert!(matches!(rx.try_recv(), Ok(Command::Shutdown)));
    }

    #[test]
    fn timer_can_be_started_from_a_thread_without_a_runtime() {
        let runtime = Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let timer = spawn_timer(runtime.handle(), Duration::from_millis(10));
        runtime
            .block_on(async { tokio::time::timeout(Duration::from_secs(5), timer).await })
            .expect("the timer ends in time")
            .expect("the timer task does not panic");
    }

    #[test]
    fn closed_channel_drops_the_command() {
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        assert!(try_send(&tx, Command::Shutdown).is_ok());
    }
}

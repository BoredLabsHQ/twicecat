//! Threads for the media of all calls. LiveKit's queues are short (100 ms of
//! decoded audio, 50 ms in the microphone source), so a task waiting behind the
//! core's other work for longer is heard as gaps, or seen as a frozen picture.

use std::future::Future;
use std::sync::OnceLock;

use tokio::runtime::Handle;
use tokio::task::JoinHandle;

/// One thread for every track of a kind, started by the first task.
pub(super) struct MediaThread {
    name: &'static str,
    runtime: OnceLock<Option<Handle>>,
}

/// Moves call audio between LiveKit and our voice engine.
pub(super) static AUDIO: MediaThread = MediaThread::new("twicecat-call-audio");
/// Copies received frames out of libwebrtc, and sends a shared screen that
/// does not change again (`capture`).
pub(super) static VIDEO: MediaThread = MediaThread::new("twicecat-call-video");

impl MediaThread {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            runtime: OnceLock::new(),
        }
    }

    pub(super) fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) -> JoinHandle<()> {
        match self.runtime.get_or_init(|| self.start()) {
            Some(runtime) => runtime.spawn(task),
            None => {
                tracing::warn!(
                    "no {} thread; its task runs on the core's runtime",
                    self.name
                );
                tokio::spawn(task)
            }
        }
    }

    fn start(&self) -> Option<Handle> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .ok()?;
        let handle = runtime.handle().clone();
        std::thread::Builder::new()
            .name(self.name.into())
            .spawn(move || runtime.block_on(std::future::pending::<()>()))
            .ok()?;
        Some(handle)
    }
}

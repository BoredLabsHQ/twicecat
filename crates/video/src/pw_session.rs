//! What every PipeWire stream here needs: a connection, and a thread whose main
//! loop runs until its handle is dropped.

use std::io::Cursor;
use std::os::fd::OwnedFd;
use std::sync::mpsc;
use std::thread::JoinHandle;

use pipewire as pw;
use pw::context::ContextRc;
use pw::core::CoreRc;
use pw::main_loop::MainLoopRc;
use pw::spa::pod::serialize::PodSerializer;
use pw::spa::pod::{Object, Value};

use crate::capture::CaptureError;

pub(crate) struct Session {
    pub mainloop: MainLoopRc,
    _context: ContextRc,
    pub core: CoreRc,
}

impl Session {
    /// To a portal's remote, or the session's own daemon when `None`.
    pub(crate) fn connect(remote: Option<OwnedFd>) -> Result<Self, CaptureError> {
        pw::init();
        let mainloop =
            MainLoopRc::new(None).map_err(|_| CaptureError::Failed("no PipeWire main loop"))?;
        let context = ContextRc::new(&mainloop, None)
            .map_err(|_| CaptureError::Failed("no PipeWire context"))?;
        let core = match remote {
            Some(fd) => context.connect_fd_rc(fd, None),
            None => context.connect_rc(None),
        }
        .map_err(|_| CaptureError::Unavailable("no PipeWire daemon"))?;
        Ok(Self {
            mainloop,
            _context: context,
            core,
        })
    }
}

/// Dropping it ends the main loop and joins the thread.
pub(crate) struct LoopThread {
    stop: pw::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for LoopThread {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl LoopThread {
    /// Returns once `run` calls [`Running::until_stopped`], or with its error.
    pub(crate) fn start(
        name: &str,
        run: impl FnOnce(Running) -> Result<(), CaptureError> + Send + 'static,
    ) -> Result<Self, CaptureError> {
        let (stop, stopped) = pw::channel::channel::<()>();
        let (ready, started) = mpsc::sync_channel(1);
        let running = Running {
            stopped,
            ready: ready.clone(),
        };
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                if let Err(e) = run(running) {
                    let _ = ready.send(Err(e));
                }
            })
            .map_err(|_| CaptureError::Failed("no thread for PipeWire"))?;
        match started.recv() {
            Ok(Ok(())) => Ok(Self {
                stop,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(CaptureError::Failed("the PipeWire thread stopped"))
            }
        }
    }
}

pub(crate) struct Running {
    stopped: pw::channel::Receiver<()>,
    ready: mpsc::SyncSender<Result<(), CaptureError>>,
}

impl Running {
    /// Tells the starter that all is set up, then runs the loop until the
    /// [`LoopThread`] is dropped.
    pub(crate) fn until_stopped(self, mainloop: &MainLoopRc) {
        let _ = self.ready.send(Ok(()));
        let quit = mainloop.clone();
        let _stop = self.stopped.attach(mainloop.loop_(), move |()| quit.quit());
        mainloop.run();
    }
}

pub(crate) fn serialize(object: Object) -> Option<Vec<u8>> {
    PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object))
        .ok()
        .map(|(cursor, _)| cursor.into_inner())
}

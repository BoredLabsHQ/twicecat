//! Raw X11 input events, whatever window has the focus, read on a thread of
//! their own.

use std::sync::Arc;
use std::thread::JoinHandle;

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

/// Dropping it wakes the thread with a message to `window` and joins it.
pub(crate) struct RawListener {
    conn: Arc<RustConnection>,
    window: xproto::Window,
    thread: Option<JoinHandle<()>>,
}

impl RawListener {
    /// `run` reads the events with [`RawEvents::next`] until it returns `None`.
    pub(crate) fn start(
        name: &str,
        mask: xinput::XIEventMask,
        run: impl FnOnce(&RawEvents) + Send + 'static,
    ) -> Result<Self, String> {
        let (conn, window) = listen(mask)?;
        let conn = Arc::new(conn);
        let events = RawEvents {
            conn: conn.clone(),
            window,
        };
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || run(&events))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            conn,
            window,
            thread: Some(thread),
        })
    }
}

impl Drop for RawListener {
    fn drop(&mut self) {
        let wake =
            xproto::ClientMessageEvent::new(32, self.window, xproto::AtomEnum::NONE, [0_u32; 5]);
        // An error means the connection is gone, and the thread with it.
        let _ = self
            .conn
            .send_event(false, self.window, xproto::EventMask::NO_EVENT, wake);
        let _ = self.conn.flush();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) struct RawEvents {
    conn: Arc<RustConnection>,
    window: xproto::Window,
}

impl RawEvents {
    /// `None` when the listener was dropped; an error when the connection is
    /// lost.
    pub(crate) fn next(&self) -> Option<Result<Event, String>> {
        match self.conn.wait_for_event() {
            Ok(Event::ClientMessage(e)) if e.window == self.window => None,
            Ok(event) => Some(Ok(event)),
            Err(e) => Some(Err(e.to_string())),
        }
    }
}

/// Needs XInput 2.1: before it, raw events do not reach every client. The
/// window is the one `Drop` wakes the thread through.
fn listen(mask: xinput::XIEventMask) -> Result<(RustConnection, xproto::Window), String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let (conn, screen) = x11rb::connect(None).map_err(|e| text(&e))?;
    let root = conn
        .setup()
        .roots
        .get(screen)
        .ok_or("the display has no such screen")?
        .root;
    let version = conn
        .xinput_xi_query_version(2, 2)
        .map_err(|e| text(&e))?
        .reply()
        .map_err(|e| text(&e))?;
    if (version.major_version, version.minor_version) < (2, 1) {
        return Err(format!(
            "the X server has XInput {}.{}; 2.1 is needed",
            version.major_version, version.minor_version
        ));
    }
    let window = conn.generate_id().map_err(|e| text(&e))?;
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        root,
        0,
        0,
        1,
        1,
        0,
        xproto::WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &xproto::CreateWindowAux::new(),
    )
    .map_err(|e| text(&e))?
    .check()
    .map_err(|e| text(&e))?;
    conn.xinput_xi_select_events(
        root,
        &[xinput::EventMask {
            deviceid: xinput::Device::ALL_MASTER.into(),
            mask: vec![mask],
        }],
    )
    .map_err(|e| text(&e))?
    .check()
    .map_err(|e| text(&e))?;
    Ok((conn, window))
}

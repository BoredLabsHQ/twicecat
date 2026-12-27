//! A low-level Windows input hook on a thread of its own, whose message loop the
//! hook procedure runs in.

use std::sync::mpsc;
use std::thread::JoinHandle;

use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, HOOKPROC, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WINDOWS_HOOK_ID, WM_QUIT, WM_TIMER, WM_USER,
};

pub(crate) enum HookError {
    /// No thread, or Windows refused the hook; why.
    Refused(String),
    /// The thread ended before it said whether the hook was set.
    Ended,
}

/// Dropping it removes the hook and waits for its thread.
pub(crate) struct HookThread {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl HookThread {
    /// All run on the hook's thread: `setup` once the hook is set, before any
    /// event reaches `procedure`, `on_timer` for each `WM_TIMER`, and `teardown`
    /// once the hook is removed.
    pub(crate) fn start(
        name: &str,
        hook: WINDOWS_HOOK_ID,
        procedure: HOOKPROC,
        setup: impl FnOnce() + Send + 'static,
        on_timer: fn(),
        teardown: impl FnOnce() + Send + 'static,
    ) -> Result<Self, HookError> {
        let (started, thread_id) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || run(hook, procedure, setup, on_timer, teardown, &started))
            .map_err(|e| HookError::Refused(e.to_string()))?;
        match thread_id.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(reason)) => {
                let _ = thread.join();
                Err(HookError::Refused(reason))
            }
            Err(_) => {
                let _ = thread.join();
                Err(HookError::Ended)
            }
        }
    }
}

impl Drop for HookThread {
    fn drop(&mut self) {
        // SAFETY: a plain call; the thread has a message queue (`run` made it
        // before sending its ID).
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    hook: WINDOWS_HOOK_ID,
    procedure: HOOKPROC,
    setup: impl FnOnce(),
    on_timer: fn(),
    teardown: impl FnOnce(),
    started: &mpsc::Sender<Result<u32, String>>,
) {
    // SAFETY: MSG is plain data; all zeroes is a valid value.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: plain calls with valid arguments. Peeking makes the thread's
    // message queue, so `Drop`'s WM_QUIT reaches it. A low-level hook may name
    // the executable's own module.
    let handle = unsafe {
        PeekMessageW(
            &mut msg,
            std::ptr::null_mut(),
            WM_USER,
            WM_USER,
            PM_NOREMOVE,
        );
        SetWindowsHookExW(hook, procedure, GetModuleHandleW(std::ptr::null()), 0)
    };
    if handle.is_null() {
        let _ = started.send(Err(std::io::Error::last_os_error().to_string()));
        return;
    }
    setup();
    // SAFETY: a plain call.
    let _ = started.send(Ok(unsafe { GetCurrentThreadId() }));
    // The hook procedure runs from here, until WM_QUIT (0) or an error (-1).
    // SAFETY: `msg` is a valid MSG to write into.
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        if msg.message == WM_TIMER {
            on_timer();
        }
    }
    // SAFETY: the hook this thread set.
    unsafe { UnhookWindowsHookEx(handle) };
    teardown();
}

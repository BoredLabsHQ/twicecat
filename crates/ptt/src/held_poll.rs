//! Notices a release that a Windows low-level hook is not shown: it sees nothing
//! while the secure desktop is up (Win+L, an elevation prompt), and the
//! microphone would stay open.

/// The system may read a key as up all along, when another program's hook takes
/// it, so only one it has shown down can be released.
#[derive(Default)]
struct Readings {
    seen_down: bool,
}

impl Readings {
    fn released(&mut self, down: bool) -> bool {
        self.seen_down |= down;
        self.seen_down && !down
    }
}

#[cfg(target_os = "windows")]
pub(crate) use windows::HeldPoll;

#[cfg(target_os = "windows")]
mod windows {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY};
    use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

    use super::Readings;

    const INTERVAL_MS: u32 = 100;

    /// Sends its thread a `WM_TIMER` every 100 ms while the key is held; the
    /// message loop then asks [`HeldPoll::released`]. Belongs to that thread.
    pub(crate) struct HeldPoll {
        key: VIRTUAL_KEY,
        timer: usize,
        readings: Readings,
    }

    impl HeldPoll {
        pub(crate) fn start(key: VIRTUAL_KEY) -> Self {
            // SAFETY: a plain call; without a window the timer posts to this
            // thread's queue. 0 on failure: then nothing polls.
            let timer = unsafe { SetTimer(std::ptr::null_mut(), 0, INTERVAL_MS, None) };
            Self {
                key,
                timer,
                readings: Readings::default(),
            }
        }

        pub(crate) fn released(&mut self) -> bool {
            // SAFETY: a plain call; the high bit is set while the key is down.
            // It reads as up while another desktop is active.
            let down = unsafe { GetAsyncKeyState(i32::from(self.key)) } < 0;
            self.readings.released(down)
        }
    }

    impl Drop for HeldPoll {
        fn drop(&mut self) {
            if self.timer != 0 {
                // SAFETY: the timer this thread set.
                unsafe { KillTimer(std::ptr::null_mut(), self.timer) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_seen_down_then_up_is_released() {
        let mut r = Readings::default();
        assert!(!r.released(true));
        assert!(!r.released(true));
        assert!(r.released(false));
    }

    #[test]
    fn a_key_the_system_never_shows_down_stays_held() {
        let mut r = Readings::default();
        assert!(!r.released(false));
        assert!(!r.released(false));
    }
}

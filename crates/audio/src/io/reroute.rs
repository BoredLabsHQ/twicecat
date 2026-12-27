//! When a stream opened by `io::cpal` must be reopened, and where: WASAPI never
//! moves a stream itself. The signals come from other threads (error callbacks,
//! our WASAPI streams, the MMDevice API's notifications), which only set flags
//! here and wake the processing thread; it acts between frames.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::thread::Thread;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Placement {
    /// On the device the user chose; it stays there.
    Chosen = 0,
    /// Nothing was chosen; it follows the default.
    Default = 1,
    /// On the default because the chosen device is gone; it goes back when that
    /// one returns, and follows the default meanwhile.
    FellBack = 2,
    /// No device to open.
    Missing = 3,
}

impl Placement {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Chosen,
            1 => Self::Default,
            2 => Self::FellBack,
            _ => Self::Missing,
        }
    }
}

#[derive(Debug)]
struct Side {
    placement: AtomicU8,
    requested: AtomicBool,
    /// Reopen, unless the stream is already on the new default.
    default_moved: AtomicBool,
    /// See whether a displaced stream can go back.
    check: AtomicBool,
}

impl Side {
    fn new() -> Self {
        Self {
            placement: AtomicU8::new(Placement::Missing as u8),
            requested: AtomicBool::new(false),
            default_moved: AtomicBool::new(false),
            check: AtomicBool::new(false),
        }
    }
}

#[derive(Debug)]
pub(super) struct Reroute {
    thread: Thread,
    /// Playback, capture.
    sides: [Side; 2],
}

impl Reroute {
    /// The signals wake `thread`, the processing thread.
    pub(super) fn new(thread: Thread) -> Self {
        Self {
            thread,
            sides: [Side::new(), Side::new()],
        }
    }

    fn side(&self, input: bool) -> &Side {
        &self.sides[usize::from(input)]
    }

    pub(super) fn placed(&self, input: bool, placement: Placement) {
        self.side(input)
            .placement
            .store(placement as u8, Ordering::Release);
    }

    pub(super) fn placement(&self, input: bool) -> Placement {
        Placement::from_u8(self.side(input).placement.load(Ordering::Acquire))
    }

    fn request(&self, input: bool) {
        self.side(input).requested.store(true, Ordering::Release);
        self.thread.unpark();
    }

    /// The device went away or the stream became unusable: reopen it wherever
    /// it now belongs.
    pub(super) fn lost(&self, input: bool) {
        self.request(input);
    }

    /// A stream on a chosen device stays. The processing thread first checks
    /// whether the stream is already on the new default
    /// ([`take_default_moved`](Self::take_default_moved)): one reopened because
    /// its device went away often is. Called on Windows only.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(super) fn default_changed(&self, input: bool) {
        if self.placement(input) != Placement::Chosen {
            self.side(input)
                .default_moved
                .store(true, Ordering::Release);
            self.thread.unpark();
        }
    }

    /// Clears the flag.
    pub(super) fn take_default_moved(&self, input: bool) -> bool {
        self.side(input).default_moved.swap(false, Ordering::AcqRel)
    }

    /// A displaced stream may go back; whether it can is checked on the
    /// processing thread ([`take_check`](Self::take_check)). Called on Windows
    /// only.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub(super) fn devices_changed(&self) {
        for input in [false, true] {
            if matches!(
                self.placement(input),
                Placement::FellBack | Placement::Missing
            ) {
                self.side(input).check.store(true, Ordering::Release);
                self.thread.unpark();
            }
        }
    }

    /// Clears the flag.
    pub(super) fn take_check(&self, input: bool) -> bool {
        self.side(input).check.swap(false, Ordering::AcqRel)
    }

    /// For the processing thread itself, so it wakes nobody.
    pub(super) fn reopen_later(&self, input: bool) {
        self.side(input).requested.store(true, Ordering::Release);
    }

    /// Does not clear the flag.
    pub(super) fn requested(&self, input: bool) -> bool {
        self.side(input).requested.load(Ordering::Acquire)
    }

    pub(super) fn take_request(&self, input: bool) -> bool {
        self.side(input).requested.swap(false, Ordering::AcqRel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reroute() -> Reroute {
        Reroute::new(std::thread::current())
    }

    #[test]
    fn a_lost_stream_is_reopened_wherever_it_is() {
        for placement in [
            Placement::Chosen,
            Placement::Default,
            Placement::FellBack,
            Placement::Missing,
        ] {
            let r = reroute();
            r.placed(true, placement);
            r.lost(true);
            assert!(r.take_request(true), "{placement:?}");
            assert!(!r.take_request(true), "taken once");
            assert!(!r.requested(false), "the other direction is untouched");
        }
    }

    #[test]
    fn a_new_default_moves_all_but_a_chosen_device() {
        for (placement, moves) in [
            (Placement::Chosen, false),
            (Placement::Default, true),
            (Placement::FellBack, true),
            (Placement::Missing, true),
        ] {
            let r = reroute();
            r.placed(false, placement);
            r.default_changed(false);
            assert_eq!(r.take_default_moved(false), moves, "{placement:?}");
            assert!(!r.take_default_moved(false), "taken once");
            assert!(!r.requested(false), "the processing thread decides");
        }
    }

    #[test]
    fn device_changes_check_only_displaced_streams() {
        for (placement, checks) in [
            (Placement::Chosen, false),
            (Placement::Default, false),
            (Placement::FellBack, true),
            (Placement::Missing, true),
        ] {
            let r = reroute();
            r.placed(true, placement);
            r.placed(false, Placement::Chosen);
            r.devices_changed();
            assert_eq!(r.take_check(true), checks, "{placement:?}");
            assert!(!r.take_check(true), "taken once");
            assert!(!r.take_check(false));
            assert!(!r.requested(true), "a check is not a reopen");
        }
    }
}

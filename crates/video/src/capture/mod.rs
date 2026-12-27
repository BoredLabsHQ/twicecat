//! Screen and camera capture. A capturer converts every frame to NV12 on its own
//! thread before it hands it over: screens to BT.709 limited range (what we send),
//! cameras in their own colour space.
//!
//! Frames, window titles, camera identifiers and restore tokens are never logged.

#[cfg(target_os = "linux")]
pub mod camera;
#[cfg(target_os = "linux")]
pub mod mjpeg;
#[cfg(target_os = "linux")]
pub mod portal;
#[cfg(target_os = "linux")]
pub(crate) mod pw_video;
#[cfg(all(target_os = "linux", any(test, feature = "test-camera")))]
pub mod test_camera;
#[cfg(target_os = "linux")]
pub mod x11;

use crate::CpuFrame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureEnd {
    /// Stopped outside the app (the compositor's "stop sharing", a closed
    /// window).
    Stopped,
    /// It failed (the stream broke, the window vanished).
    Lost,
}

/// Called on the capturer's thread.
pub trait FrameSink: Send + 'static {
    /// NV12, at most `max_fps` a second. Only frames converted on the GPU are scaled
    /// down to the capture's `max_size`.
    fn frame(&mut self, frame: CpuFrame);
    /// No frame follows. Called at most once, and not when the capture is
    /// dropped.
    fn ended(&mut self, end: CaptureEnd);
}

/// Messages are fixed text.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CaptureError {
    #[error("screen sharing was cancelled")]
    Cancelled,
    /// No portal, no X server, or a missing feature.
    #[error("screen sharing is not available: {0}")]
    Unavailable(&'static str),
    #[error("that screen or window is not available")]
    NoSuchSource,
    #[error("screen capture failed: {0}")]
    Failed(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenBackend {
    /// The system shows its own picker.
    Portal,
    /// Our own picker and MIT-SHM capture, without a portal.
    X11,
}

impl ScreenBackend {
    /// A Wayland session uses the portal; an X11 one our own picker (the portal
    /// on X11 offers less, and only on some desktops). `None` without a display.
    pub fn detect() -> Option<Self> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        Self::from_env(
            var("XDG_SESSION_TYPE").as_deref(),
            var("WAYLAND_DISPLAY").is_some(),
            var("DISPLAY").is_some(),
        )
    }

    fn from_env(session_type: Option<&str>, wayland: bool, x11: bool) -> Option<Self> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        match session_type {
            Some("wayland") => Some(Self::Portal),
            Some("x11") if x11 => Some(Self::X11),
            _ if wayland => Some(Self::Portal),
            _ if x11 => Some(Self::X11),
            _ => None,
        }
    }
}

/// The largest even size (4:2:0) with the same aspect that fits in the maximum;
/// never scaled up.
pub fn fit_size((width, height): (u32, u32), (max_w, max_h): (u32, u32)) -> (u32, u32) {
    let (w, h) = (u64::from(width.max(2)), u64::from(height.max(2)));
    let (mw, mh) = (u64::from(max_w.max(2)), u64::from(max_h.max(2)));
    let (w, h) = if w <= mw && h <= mh {
        (w, h)
    } else if w * mh >= h * mw {
        (mw, (h * mw / w).max(2))
    } else {
        ((w * mh / h).max(2), mh)
    };
    let even = |v: u64| u32::try_from(v & !1).unwrap_or(!1).max(2);
    (even(w), even(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backend_follows_the_session() {
        let pick = ScreenBackend::from_env;
        if cfg!(target_os = "linux") {
            assert_eq!(
                pick(Some("wayland"), true, true),
                Some(ScreenBackend::Portal)
            );
            // Xwayland's DISPLAY does not make a Wayland session X11.
            assert_eq!(
                pick(Some("wayland"), false, true),
                Some(ScreenBackend::Portal)
            );
            assert_eq!(pick(Some("x11"), false, true), Some(ScreenBackend::X11));
            assert_eq!(pick(None, true, true), Some(ScreenBackend::Portal));
            assert_eq!(pick(None, false, true), Some(ScreenBackend::X11));
            assert_eq!(pick(Some("tty"), false, false), None);
        } else {
            assert_eq!(pick(Some("wayland"), true, true), None);
        }
    }

    #[test]
    fn sizes_fit_keeping_their_shape_and_even() {
        assert_eq!(fit_size((1920, 1080), (3840, 2160)), (1920, 1080));
        assert_eq!(fit_size((3840, 2160), (1920, 1080)), (1920, 1080));
        // A tall window keeps its shape.
        assert_eq!(fit_size((1000, 3000), (1920, 1080)), (360, 1080));
        // A wide one too.
        assert_eq!(fit_size((5120, 1440), (1920, 1080)), (1920, 540));
        // Odd sizes become even.
        assert_eq!(fit_size((1365, 767), (1920, 1080)), (1364, 766));
        assert_eq!(fit_size((1, 1), (1920, 1080)), (2, 2));
    }
}

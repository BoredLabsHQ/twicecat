//! Our screen and camera as captured, before and while their track is sent.
//!
//! A capture starts before its track is published: the portal's picker must be
//! answered first, and the track takes the captured size. A camera's frames
//! sent to its [`PusherSlot`] until then are dropped; of a screen the last one
//! is kept, because a window that does not change sends no other (see
//! [`STILL_EVERY`]). A capture that ends by itself says so with its serial, so
//! the engine stops that share, never a newer one.
//!
//! Frames and window titles are never logged.

#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use twicecat_video::CpuFrame;
use twicecat_video::capture::CaptureEnd;
#[cfg(target_os = "linux")]
use twicecat_video::capture::FrameSink;

use super::media_thread;
#[cfg(target_os = "linux")]
use super::video::{is_sent_as_is, to_sent};
use crate::api::VideoKind;

pub(crate) enum Capture {
    /// The ScreenCast portal (Wayland).
    #[cfg(target_os = "linux")]
    Portal(twicecat_video::capture::portal::ScreenShare),
    /// MIT-SHM (X11).
    #[cfg(target_os = "linux")]
    X11(twicecat_video::capture::x11::X11Capture),
    /// PipeWire.
    #[cfg(target_os = "linux")]
    Camera(twicecat_video::capture::camera::Camera),
}

impl Capture {
    /// Also closes the portal session. Runs off the async threads where it
    /// waits for the capture thread.
    pub(crate) async fn stop(self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Portal(share) => share.close().await,
            #[cfg(target_os = "linux")]
            Self::X11(capture) => {
                let _ = tokio::task::spawn_blocking(move || drop(capture)).await;
            }
            #[cfg(target_os = "linux")]
            Self::Camera(camera) => {
                let _ = tokio::task::spawn_blocking(move || drop(camera)).await;
            }
        }
    }
}

/// A shared screen whose picture stays the same is sent again this often. The
/// ScreenCast portal delivers a frame only when something changes, but someone
/// who joins, or takes another layer, sees nothing until the encoder gets a
/// frame to make a keyframe of.
const STILL_EVERY: Duration = Duration::from_millis(500);

/// Puts frames into a track.
pub(crate) trait Pusher: Send {
    fn push(&mut self, frame: &CpuFrame);
    /// A frame the self-view shows already.
    fn push_again(&mut self, frame: &CpuFrame);
}

/// Where a capture's frames go while its track is sent.
#[derive(Clone, Default)]
pub(crate) struct PusherSlot(Arc<StdMutex<Slot>>);

#[derive(Default)]
struct Slot {
    pusher: Option<Box<dyn Pusher>>,
    /// A shared screen's newest frame, ready to send, and when it was last
    /// sent. Never a camera's: it keeps sending by itself.
    last: Option<(CpuFrame, Instant)>,
    /// Sends `last` again while there is a pusher.
    repeating: Option<JoinHandle<()>>,
}

impl Slot {
    fn stop(&mut self) {
        self.pusher = None;
        if let Some(repeating) = self.repeating.take() {
            repeating.abort();
        }
    }

    fn repeat(&mut self) {
        if let (Some(pusher), Some((frame, sent))) = (self.pusher.as_mut(), self.last.as_mut())
            && sent.elapsed() >= STILL_EVERY
        {
            pusher.push_again(frame);
            *sent = Instant::now();
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.stop();
    }
}

impl PusherSlot {
    /// A screen's last frame goes to the new track at once: until a track gets
    /// one, LiveKit sends black in its place.
    pub(crate) fn set(&self, mut pusher: Box<dyn Pusher>, kind: VideoKind) {
        let mut slot = self.0.lock().expect("pusher slot lock");
        slot.stop();
        if let Some((frame, sent)) = slot.last.as_mut() {
            pusher.push(frame);
            *sent = Instant::now();
        }
        slot.pusher = Some(pusher);
        if kind == VideoKind::Screen {
            let weak = Arc::downgrade(&self.0);
            slot.repeating = Some(media_thread::VIDEO.spawn(async move {
                loop {
                    tokio::time::sleep(STILL_EVERY).await;
                    let Some(slot) = weak.upgrade() else {
                        break;
                    };
                    slot.lock().expect("pusher slot lock").repeat();
                }
            }));
        }
    }

    pub(crate) fn clear(&self) {
        self.0.lock().expect("pusher slot lock").stop();
    }

    #[cfg(target_os = "linux")]
    fn frame(&self, kind: VideoKind, frame: CpuFrame) {
        // Converted once, however often it is sent.
        let Some(frame) = into_sent(frame) else {
            return;
        };
        let mut slot = self.0.lock().expect("pusher slot lock");
        if let Some(pusher) = slot.pusher.as_mut() {
            pusher.push(&frame);
        }
        if kind == VideoKind::Screen {
            slot.last = Some((frame, Instant::now()));
        }
    }
}

/// Identifies one capture, to match its end to the share it belongs to.
pub(crate) type CaptureSerial = u64;

#[cfg(target_os = "linux")]
pub(crate) fn next_serial() -> CaptureSerial {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(crate) type CaptureEnded = (VideoKind, CaptureSerial, CaptureEnd);

/// As our tracks send it (NV12, BT.709 limited range); `None` when the
/// converter refuses the frame.
#[cfg(target_os = "linux")]
fn into_sent(frame: CpuFrame) -> Option<CpuFrame> {
    if is_sent_as_is(&frame) {
        Some(frame)
    } else {
        to_sent(&frame)
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct CaptureSink {
    pub slot: PusherSlot,
    pub kind: VideoKind,
    pub serial: CaptureSerial,
    pub ended: mpsc::UnboundedSender<CaptureEnded>,
}

#[cfg(target_os = "linux")]
impl FrameSink for CaptureSink {
    fn frame(&mut self, frame: CpuFrame) {
        self.slot.frame(self.kind, frame);
    }

    fn ended(&mut self, end: CaptureEnd) {
        let _ = self.ended.send((self.kind, self.serial, end));
    }
}

/// Feeds the camera preview, converted to what the self-view shows (BT.709
/// limited range).
#[cfg(target_os = "linux")]
pub(crate) struct PreviewSink {
    pub feed: crate::api::VideoFeedSender,
    pub serial: CaptureSerial,
    pub ended: mpsc::UnboundedSender<CaptureEnded>,
}

#[cfg(target_os = "linux")]
impl FrameSink for PreviewSink {
    fn frame(&mut self, frame: CpuFrame) {
        use super::video::{clock_us, to_api_frame};
        if let Some(frame) = into_sent(frame) {
            self.feed.send(to_api_frame(&frame, clock_us()));
        }
    }

    fn ended(&mut self, end: CaptureEnd) {
        let _ = self.ended.send((VideoKind::Camera, self.serial, end));
    }
}

pub(crate) struct Captured {
    pub capture: Capture,
    pub slot: PusherSlot,
    pub serial: CaptureSerial,
    /// In physical pixels, when known.
    pub size: Option<(u32, u32)>,
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use twicecat_video::{ColorSpace, PixelFormat};

    use super::*;

    /// What a track got: each frame's brightness, and whether the self-view
    /// got it too.
    #[derive(Clone, Default)]
    struct Sent(Arc<StdMutex<Vec<(u8, bool)>>>);

    impl Sent {
        fn take(&self) -> Vec<(u8, bool)> {
            std::mem::take(&mut self.0.lock().unwrap())
        }
    }

    impl Pusher for Sent {
        fn push(&mut self, frame: &CpuFrame) {
            let luma = frame.planes()[0].data[0];
            self.0.lock().unwrap().push((luma, true));
        }

        fn push_again(&mut self, frame: &CpuFrame) {
            let luma = frame.planes()[0].data[0];
            self.0.lock().unwrap().push((luma, false));
        }
    }

    fn picture(luma: u8) -> CpuFrame {
        let color = ColorSpace::default();
        CpuFrame::filled(
            PixelFormat::Nv12,
            32,
            18,
            &[luma, 128],
            color,
            Duration::ZERO,
        )
        .unwrap()
    }

    fn on_a_track(slot: &PusherSlot, kind: VideoKind) -> Sent {
        let sent = Sent::default();
        slot.set(Box::new(sent.clone()), kind);
        sent
    }

    #[tokio::test]
    async fn a_still_screen_reaches_each_new_track_and_is_sent_again() {
        let slot = PusherSlot::default();
        // Before the track exists: only the newest counts.
        slot.frame(VideoKind::Screen, picture(100));
        slot.frame(VideoKind::Screen, picture(180));
        let first = on_a_track(&slot, VideoKind::Screen);
        assert_eq!(first.take(), [(180, true)]);
        tokio::time::sleep(STILL_EVERY * 3).await;
        let again = first.take();
        assert!((1..=3).contains(&again.len()), "{again:?}");
        assert!(again.iter().all(|f| *f == (180, false)), "{again:?}");

        // Published again, as after a new upload limit.
        slot.clear();
        let second = on_a_track(&slot, VideoKind::Screen);
        assert_eq!(second.take(), [(180, true)]);
        tokio::time::sleep(STILL_EVERY * 3).await;
        assert_eq!(first.take(), []);
        assert!(!second.take().is_empty());

        slot.clear();
        second.take();
        tokio::time::sleep(STILL_EVERY * 3).await;
        assert_eq!(second.take(), []);
    }

    #[tokio::test]
    async fn a_moving_screen_is_not_sent_twice() {
        let slot = PusherSlot::default();
        let sent = on_a_track(&slot, VideoKind::Screen);
        for luma in 0..15 {
            slot.frame(VideoKind::Screen, picture(luma));
            tokio::time::sleep(STILL_EVERY / 10).await;
        }
        let sent = sent.take();
        assert!(sent.iter().all(|(_, shown)| *shown), "{sent:?}");
        assert_eq!(sent.len(), 15);
    }

    #[tokio::test]
    async fn an_old_camera_picture_is_never_sent() {
        let slot = PusherSlot::default();
        slot.frame(VideoKind::Camera, picture(100));
        let sent = on_a_track(&slot, VideoKind::Camera);
        assert_eq!(sent.take(), []);
        slot.frame(VideoKind::Camera, picture(180));
        tokio::time::sleep(STILL_EVERY * 3).await;
        assert_eq!(sent.take(), [(180, true)]);
    }
}

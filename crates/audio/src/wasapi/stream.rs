//! Our own WASAPI streams, so that each is marked as a call:
//! `AudioCategory_Communications` must be set before `Initialize`, which cpal
//! leaves no way to do. Windows then ducks other applications and uses a
//! Bluetooth headset's headset profile.
//!
//! Each stream runs on its own thread at MMCSS priority. Windows converts to
//! and from the device's format (`AUTOCONVERTPCM`): the rings carry 48 kHz mono
//! `f32`.

use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDCLNT_STREAMOPTIONS_NONE,
    AudioCategory_Communications, AudioClientProperties, IAudioCaptureClient, IAudioClient2,
    IAudioRenderClient, WAVEFORMATEX,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::core::HSTRING;

use crate::AudioError;
use crate::frame::SAMPLE_RATE;
use crate::pipeline::IoCounters;

/// `WAVE_FORMAT_IEEE_FLOAT` (mmreg.h).
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

/// 10 ms (one frame), in 100 ns units.
const BUFFER_100NS: i64 = 100_000;

/// A loopback gets no event while nothing plays, and a stop must not wait long.
const WAIT_MS: u32 = 100;

pub(crate) enum Side {
    Capture {
        ring: rtrb::Producer<f32>,
        counters: Arc<IoCounters>,
    },
    Render {
        ring: rtrb::Consumer<f32>,
        counters: Arc<IoCounters>,
    },
    /// What the render device plays: the echo reference.
    Loopback { ring: rtrb::Producer<f32> },
}

/// Dropping it stops it and waits for its thread.
pub(crate) struct Stream {
    /// Shared with the thread; closed when both are done with it.
    stop: Arc<OwnedEvent>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: a valid event handle owned by `self.stop`.
        let _ = unsafe { SetEvent(self.stop.0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct OwnedEvent(HANDLE);

// SAFETY: an event handle may be signalled and waited on from any thread.
unsafe impl Send for OwnedEvent {}
// SAFETY: as above; `SetEvent` and waits are thread-safe.
unsafe impl Sync for OwnedEvent {}

impl OwnedEvent {
    /// Auto-reset, not signalled.
    fn new() -> Result<Self, AudioError> {
        // SAFETY: no security attributes, no name; the handle is owned and
        // closed by `Self`.
        unsafe { CreateEventW(None, false, false, None) }
            .map(Self)
            .map_err(|_| AudioError::Backend)
    }
}

impl Drop for OwnedEvent {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateEventW and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// `endpoint` is cpal's ID without its `wasapi:` prefix. Returns once the
/// stream runs or failed to; `on_lost` is called from its thread if the device
/// later goes away or the stream fails.
pub(crate) fn open(
    endpoint: &str,
    side: Side,
    on_lost: impl Fn() + Send + 'static,
) -> Result<Stream, AudioError> {
    let stop = Arc::new(OwnedEvent::new()?);
    let (ready_tx, ready) = mpsc::sync_channel(1);
    let endpoint = endpoint.to_owned();
    let thread_stop = stop.clone();
    let name = match side {
        Side::Capture { .. } => "twicecat-wasapi-capture",
        Side::Render { .. } => "twicecat-wasapi-render",
        Side::Loopback { .. } => "twicecat-wasapi-loopback",
    };
    let thread = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let client = match Client::open(&endpoint, &side) {
                Ok(client) => client,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(()));
            if !client.run(side, &thread_stop) {
                on_lost();
            }
        })
        .map_err(|_| AudioError::Internal)?;
    match ready.recv() {
        Ok(Ok(())) => Ok(Stream {
            stop,
            thread: Some(thread),
        }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err(AudioError::Internal)
        }
    }
}

struct Client {
    audio: IAudioClient2,
    io: Io,
    event: OwnedEvent,
    /// The device buffer's length (render).
    buffer_frames: u32,
}

enum Io {
    Capture(IAudioCaptureClient),
    Render(IAudioRenderClient),
}

impl Client {
    fn open(endpoint: &str, side: &Side) -> Result<Self, AudioError> {
        let loopback = matches!(side, Side::Loopback { .. });
        let enumerator = super::enumerator().ok_or(AudioError::Backend)?;
        let event = OwnedEvent::new()?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
            nChannels: 1,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * 4,
            nBlockAlign: 4,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if loopback {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        // SAFETY: COM calls on this thread, which created `enumerator` (COM
        // set up by `super::enumerator`); every pointer argument points to
        // a live local for the duration of its call; the event handle stays
        // open in `Self` for as long as the client may signal it.
        unsafe {
            let device = enumerator
                .GetDevice(&HSTRING::from(endpoint))
                .map_err(|_| AudioError::DeviceNotFound)?;
            let audio: IAudioClient2 = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|_| AudioError::Backend)?;
            if !loopback {
                let properties = AudioClientProperties {
                    cbSize: size_of::<AudioClientProperties>() as u32,
                    bIsOffload: false.into(),
                    eCategory: AudioCategory_Communications,
                    Options: AUDCLNT_STREAMOPTIONS_NONE,
                };
                audio
                    .SetClientProperties(&properties)
                    .map_err(|_| AudioError::Backend)?;
            }
            audio
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    BUFFER_100NS,
                    0,
                    &format,
                    None,
                )
                .map_err(|_| AudioError::UnsupportedFormat)?;
            audio
                .SetEventHandle(event.0)
                .map_err(|_| AudioError::Backend)?;
            let buffer_frames = audio.GetBufferSize().map_err(|_| AudioError::Backend)?;
            let io = match side {
                Side::Render { .. } => {
                    Io::Render(audio.GetService().map_err(|_| AudioError::Backend)?)
                }
                Side::Capture { .. } | Side::Loopback { .. } => {
                    Io::Capture(audio.GetService().map_err(|_| AudioError::Backend)?)
                }
            };
            audio.Start().map_err(|_| AudioError::Backend)?;
            Ok(Self {
                audio,
                io,
                event,
                buffer_frames,
            })
        }
    }

    /// `false` if the stream failed (the device went away), `true` if it was
    /// stopped.
    fn run(self, mut side: Side, stop: &OwnedEvent) -> bool {
        let raised = audio_thread_priority::promote_current_thread_to_real_time(
            crate::FRAME_LEN as u32,
            SAMPLE_RATE,
        )
        .ok();
        let handles = [stop.0, self.event.0];
        let stopped = loop {
            // SAFETY: both handles stay open for the whole loop (owned by
            // `stop` and `self.event`).
            let woke = unsafe { WaitForMultipleObjects(&handles, false, WAIT_MS) };
            if woke == WAIT_OBJECT_0 {
                break true;
            }
            let moved = match (&self.io, &mut side) {
                (Io::Capture(io), Side::Capture { ring, counters }) => {
                    self.capture(io, ring, Some(counters))
                }
                (Io::Capture(io), Side::Loopback { ring }) => self.capture(io, ring, None),
                (Io::Render(io), Side::Render { ring, counters }) => {
                    self.render(io, ring, counters)
                }
                _ => Err(()),
            };
            if moved.is_err() {
                break false;
            }
        };
        // SAFETY: the client is started; stopping it is always allowed.
        let _ = unsafe { self.audio.Stop() };
        if let Some(handle) = raised {
            let _ = audio_thread_priority::demote_current_thread_from_real_time(handle);
        }
        stopped
    }

    /// Real-time: no allocation, no locks. Packets flagged silent are written
    /// as zeros.
    fn capture(
        &self,
        io: &IAudioCaptureClient,
        ring: &mut rtrb::Producer<f32>,
        counters: Option<&Arc<IoCounters>>,
    ) -> Result<(), ()> {
        loop {
            // SAFETY: COM calls on the client's thread. GetBuffer hands a
            // buffer of `frames` mono f32 samples (the format we asked for)
            // that stays valid until ReleaseBuffer, which follows.
            unsafe {
                let packet = io.GetNextPacketSize().map_err(|_| ())?;
                if packet == 0 {
                    return Ok(());
                }
                let mut data = std::ptr::null_mut();
                let mut frames = 0;
                let mut flags = 0;
                io.GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                    .map_err(|_| ())?;
                let silent = flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null();
                for i in 0..frames as usize {
                    let s = if silent {
                        0.0
                    } else {
                        *data.cast::<f32>().add(i)
                    };
                    if ring.push(s).is_err()
                        && let Some(counters) = counters
                    {
                        counters
                            .capture_overruns
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                io.ReleaseBuffer(frames).map_err(|_| ())?;
            }
            if let Some(counters) = counters {
                counters.captured(ring.buffer().capacity() - ring.slots());
            }
        }
    }

    /// Real-time: no allocation, no locks. Silence, counted, where the ring
    /// runs dry.
    fn render(
        &self,
        io: &IAudioRenderClient,
        ring: &mut rtrb::Consumer<f32>,
        counters: &IoCounters,
    ) -> Result<(), ()> {
        // SAFETY: COM calls on the client's thread. GetBuffer hands
        // `free` frames of mono f32 (our format), writable until
        // ReleaseBuffer, which follows.
        unsafe {
            let padding = self.audio.GetCurrentPadding().map_err(|_| ())?;
            let free = self.buffer_frames.saturating_sub(padding);
            if free == 0 {
                return Ok(());
            }
            let data = io.GetBuffer(free).map_err(|_| ())?.cast::<f32>();
            for i in 0..free as usize {
                let s = ring.pop().unwrap_or_else(|_| {
                    counters
                        .playback_underruns
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    0.0
                });
                *data.add(i) = s;
            }
            io.ReleaseBuffer(free, 0).map_err(|_| ())?;
        }
        Ok(())
    }
}

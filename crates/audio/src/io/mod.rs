//! Device streams and the processing thread that runs the [`Pipeline`]. Our own
//! PipeWire and WASAPI clients' streams each have a thread of their own; cpal's
//! serve elsewhere and as the fallback on Windows. cpal streams are not `Send`
//! on every platform, so they live and die on the processing thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod cpal;
mod reroute;

use crate::AudioError;
use crate::frame::{Frame, SAMPLE_RATE, SILENCE};
use crate::pipeline::{FrameProcessor, IoCounters, IoStats, Pipeline};

/// A device ID comes from [`crate::DeviceInfo::id`]; `None` follows the system
/// default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IoConfig {
    pub capture: bool,
    /// Without a usable microphone, still play, and open it once one works.
    pub capture_optional: bool,
    pub input_device: Option<String>,
    pub playback: bool,
    pub output_device: Option<String>,
    /// Also capture everything the output device plays, all applications
    /// included, for [`FrameProcessor::echo_reference`]. PipeWire and Windows
    /// only; needs `playback`.
    pub echo_reference: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamInfo {
    pub device_id: String,
    pub device_name: String,
    /// The device's, or 48 kHz where the system converts (our WASAPI and
    /// PipeWire streams).
    pub sample_rate: u32,
    /// The device's, or 1 where the system converts.
    pub channels: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IoInfo {
    pub input: Option<StreamInfo>,
    pub output: Option<StreamInfo>,
    pub echo_reference: Option<StreamInfo>,
    pub realtime: Realtime,
}

/// Whether the processing thread runs with real-time priority, which keeps it
/// on time when the CPU is busy. `TWICECAT_AUDIO_REALTIME=0` turns the request
/// off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Realtime {
    /// Linux without PipeWire, a virtual device, or turned off.
    #[default]
    NotRequested,
    Granted {
        /// `SCHED_FIFO`/`SCHED_RR`.
        priority: u32,
    },
    /// By a scheduling class with no priority number, named here (Windows'
    /// MMCSS, macOS's time-constraint policy).
    GrantedBy(&'static str),
    /// Why; processing runs at normal priority.
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IoEvent {
    /// The configured device was not found; the system default is used.
    FellBackToDefault {
        input: bool,
    },
    StreamError {
        input: bool,
        /// The backend's description (device names, no user data).
        message: String,
    },
    /// The device in use went away or the default changed; the stream was
    /// reopened on this device.
    Switched {
        input: bool,
        device: StreamInfo,
    },
    Stopped(AudioError),
}

/// A software microphone and speakers, called every 10 ms on the processing
/// thread, in real time.
pub trait VirtualDevice: Send + 'static {
    fn capture(&mut self, frame: &mut Frame);
    fn playback(&mut self, frame: &Frame);
}

/// Dropping it stops the streams and the thread.
pub struct AudioIo {
    stop: Arc<AtomicBool>,
    thread: Option<Worker>,
    /// Their own thread, stopped after processing.
    #[cfg(target_os = "linux")]
    streams: Option<crate::pw::Streams>,
    counters: Arc<IoCounters>,
    events: mpsc::Receiver<IoEvent>,
    info: IoInfo,
}

impl AudioIo {
    /// Returns once the streams run or failed to open.
    pub fn start(config: IoConfig, processor: impl FrameProcessor) -> Result<Self, AudioError> {
        if !config.capture && !config.playback {
            return Err(AudioError::NothingToOpen);
        }
        #[cfg(target_os = "linux")]
        if crate::pw::available() {
            return Self::start_pipewire(&config, processor);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let counters = Arc::new(IoCounters::default());
        let (events_tx, events) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = {
            let stop = stop.clone();
            let counters = counters.clone();
            std::thread::Builder::new()
                .name("twicecat-audio-io".into())
                .spawn(move || cpal::run(config, processor, stop, counters, events_tx, ready_tx))
                .map_err(|_| AudioError::Internal)?
        };
        let info = match ready_rx.recv() {
            Ok(Ok(info)) => info,
            Ok(Err(e)) => {
                let _ = thread.join();
                return Err(e);
            }
            Err(_) => {
                let _ = thread.join();
                return Err(AudioError::Internal);
            }
        };
        Ok(Self {
            stop,
            thread: Some(Worker::Std(thread)),
            #[cfg(target_os = "linux")]
            streams: None,
            counters,
            events,
            info,
        })
    }

    /// The streams come first: their context loads PipeWire's real-time module,
    /// and the processing thread is made through PipeWire so that module can
    /// raise it.
    #[cfg(target_os = "linux")]
    fn start_pipewire(
        config: &IoConfig,
        processor: impl FrameProcessor,
    ) -> Result<Self, AudioError> {
        let stop = Arc::new(AtomicBool::new(false));
        let counters = Arc::new(IoCounters::default());
        let (events_tx, events) = mpsc::channel();
        let opened = crate::pw::open(config, &counters, &events_tx)?;
        let mut info = opened.info;
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = {
            let stop = stop.clone();
            let counters = counters.clone();
            let (capture, playback, reference) =
                (opened.capture, opened.playback, opened.reference);
            let utils = opened.thread_utils;
            crate::pw::spawn_thread(utils, "twicecat-voice", move || {
                crate::denormals::flush_denormals_on_this_thread();
                counters.set_processing_thread();
                let realtime = if realtime_wanted() {
                    crate::pw::make_current_realtime(utils)
                } else {
                    Realtime::NotRequested
                };
                let _ = ready_tx.send(realtime);
                let mut pipeline = Pipeline::new(capture, playback, processor, counters);
                pipeline.set_echo_reference(reference);
                process(pipeline, &stop, &events_tx);
            })?
        };
        info.realtime = ready_rx.recv().map_err(|_| AudioError::Internal)?;
        Ok(Self {
            stop,
            thread: Some(Worker::PipeWire(thread)),
            streams: Some(opened.streams),
            counters,
            events,
            info,
        })
    }

    /// Paced by a 10 ms timer.
    pub fn start_virtual(
        mut device: impl VirtualDevice,
        mut processor: impl FrameProcessor,
    ) -> Result<Self, AudioError> {
        let stop = Arc::new(AtomicBool::new(false));
        let counters = Arc::new(IoCounters::default());
        let (_events_tx, events) = mpsc::channel();
        let thread = {
            let stop = stop.clone();
            let counters = counters.clone();
            std::thread::Builder::new()
                .name("twicecat-audio-virtual".into())
                .spawn(move || {
                    crate::denormals::flush_denormals_on_this_thread();
                    let tick = Duration::from_millis(10);
                    let mut next = Instant::now();
                    let mut capture = SILENCE;
                    while !stop.load(Ordering::Acquire) {
                        device.capture(&mut capture);
                        let mut playback = SILENCE;
                        processor.process(&capture, &mut playback);
                        device.playback(&playback);
                        counters.frames.fetch_add(1, Ordering::Relaxed);
                        next += tick;
                        let now = Instant::now();
                        if next > now {
                            std::thread::sleep(next - now);
                        } else {
                            // Fell behind (debugger, overloaded CI): resync.
                            next = now;
                        }
                    }
                })
                .map_err(|_| AudioError::Internal)?
        };
        let virtual_info = StreamInfo {
            device_id: "virtual".into(),
            device_name: "virtual".into(),
            sample_rate: SAMPLE_RATE,
            channels: 1,
        };
        Ok(Self {
            stop,
            thread: Some(Worker::Std(thread)),
            #[cfg(target_os = "linux")]
            streams: None,
            counters,
            events,
            info: IoInfo {
                input: Some(virtual_info.clone()),
                output: Some(virtual_info),
                echo_reference: None,
                realtime: Realtime::NotRequested,
            },
        })
    }

    pub fn info(&self) -> &IoInfo {
        &self.info
    }

    pub fn stats(&self) -> IoStats {
        self.counters.snapshot()
    }

    /// From captured audio to processing it, since the previous call (0: no
    /// wake since).
    pub fn take_recent_max_wake_us(&self) -> u64 {
        self.counters.take_recent_max_wake_us()
    }

    pub fn try_event(&self) -> Option<IoEvent> {
        self.events.try_recv().ok()
    }
}

impl Drop for AudioIo {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.counters.wake();
        if let Some(thread) = self.thread.take() {
            thread.join();
        }
        // After the thread that reads them, which the real-time module also
        // knows.
        #[cfg(target_os = "linux")]
        drop(self.streams.take());
    }
}

enum Worker {
    Std(JoinHandle<()>),
    #[cfg(target_os = "linux")]
    PipeWire(crate::pw::PwThread),
}

impl Worker {
    fn join(self) {
        match self {
            Self::Std(thread) => {
                let _ = thread.join();
            }
            #[cfg(target_os = "linux")]
            Self::PipeWire(thread) => thread.join(),
        }
    }
}

/// `TWICECAT_AUDIO_REALTIME=0` says no.
pub(super) fn realtime_wanted() -> bool {
    std::env::var_os("TWICECAT_AUDIO_REALTIME").is_none_or(|v| v != "0")
}

#[cfg(target_os = "linux")]
fn process<P: FrameProcessor>(
    pipeline: Pipeline<P>,
    stop: &AtomicBool,
    events: &mpsc::Sender<IoEvent>,
) {
    process_with(pipeline, stop, events, |_| {});
}

/// Runs until `stop`, paced by the capture stream, or by a 10 ms timer without
/// one or while it delivers nothing. `maintain` runs between frames and may swap the pipeline's streams.
fn process_with<P: FrameProcessor>(
    mut pipeline: Pipeline<P>,
    stop: &AtomicBool,
    events: &mpsc::Sender<IoEvent>,
    mut maintain: impl FnMut(&mut Pipeline<P>),
) {
    let _guard = PanicReport(events);
    let mut next_tick = Instant::now() + TICK;
    let mut captured_at = Instant::now();
    let mut timed = !pipeline.has_capture();
    while !stop.load(Ordering::Acquire) {
        maintain(&mut pipeline);
        let mut ran = pipeline.pump();
        let now = Instant::now();
        if matches!(ran, Ok(1..)) {
            captured_at = now;
        }
        let was_timed = timed;
        timed = !pipeline.has_capture() || now.duration_since(captured_at) >= CAPTURE_SILENT;
        // The timer starts from now when the microphone goes, not from the
        // ticks missed while it ran.
        if timed && !was_timed {
            next_tick = now + TICK;
        }
        if timed && matches!(ran, Ok(0)) && now >= next_tick {
            next_tick = tick_after(next_tick, now);
            ran = pipeline.tick().map(|()| 1);
        }
        match ran {
            Ok(0) if timed => {
                std::thread::park_timeout(next_tick.saturating_duration_since(Instant::now()));
            }
            // The capture callback wakes us; the timeout only bounds a missed
            // wake.
            Ok(0) => std::thread::park_timeout(CAPTURE_WAIT),
            Ok(_) => {}
            Err(e) => {
                let _ = events.send(IoEvent::Stopped(e));
                break;
            }
        }
    }
}

const TICK: Duration = Duration::from_millis(10);

/// Far behind (the computer slept: Windows counts that time), the missed ticks are
/// left out instead of being run back to back.
fn tick_after(due: Instant, now: Instant) -> Instant {
    let next = due + TICK;
    if now.saturating_duration_since(next) > CAPTURE_SILENT {
        now + TICK
    } else {
        next
    }
}

/// Tells the owner when the processing thread dies of a panic: a closed channel
/// alone looks like a healthy, silent session.
struct PanicReport<'a>(&'a mpsc::Sender<IoEvent>);

impl Drop for PanicReport<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = self.0.send(IoEvent::Stopped(AudioError::Internal));
        }
    }
}

/// The longest the processing thread sleeps without being woken.
const CAPTURE_WAIT: Duration = Duration::from_millis(50);

/// A capture stream this long without samples no longer paces playback:
/// PipeWire opens one even with no microphone to link it to.
const CAPTURE_SILENT: Duration = Duration::from_millis(200);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_missed_during_sleep_are_left_out() {
        let due = Instant::now();
        assert_eq!(tick_after(due, due), due + TICK);
        let late = due + Duration::from_millis(50);
        assert_eq!(
            tick_after(due, late),
            due + TICK,
            "a short delay is made up"
        );
        let woke = due + Duration::from_secs(3600);
        assert_eq!(tick_after(due, woke), woke + TICK);
    }

    #[test]
    fn a_panic_on_the_processing_thread_is_reported() {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let _guard = PanicReport(&tx);
            panic!("test panic");
        });
        assert!(thread.join().is_err());
        assert!(matches!(
            rx.recv(),
            Ok(IoEvent::Stopped(AudioError::Internal))
        ));
    }

    #[test]
    fn nothing_to_open_is_an_error() {
        let err = AudioIo::start(IoConfig::default(), |_: &_, _: &mut _| {});
        assert!(matches!(err, Err(AudioError::NothingToOpen)));
    }

    #[test]
    fn a_capture_stream_that_delivers_nothing_does_not_stop_playback() {
        use crate::pipeline::{CaptureSide, ring_len};
        use std::sync::atomic::AtomicUsize;
        let (mut mic, ring) = rtrb::RingBuffer::new(ring_len(SAMPLE_RATE));
        let side = CaptureSide::new(ring, SAMPLE_RATE).unwrap();
        let (silent, heard) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (silent, heard, stop) = (silent.clone(), heard.clone(), stop.clone());
            std::thread::spawn(move || {
                let count = move |capture: &Frame, _: &mut Frame| {
                    let of = if capture[0] == 0.0 { &silent } else { &heard };
                    of.fetch_add(1, Ordering::AcqRel);
                };
                let pipeline = Pipeline::new(Some(side), None, count, Arc::default());
                process_with(pipeline, &stop, &mpsc::channel().0, |_| {});
            })
        };
        let until = |count: &AtomicUsize, n: usize| {
            let start = Instant::now();
            while count.load(Ordering::Acquire) < n {
                assert!(start.elapsed() < Duration::from_secs(5), "{n} frames");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&silent, 10);
        // The microphone comes: its samples are used, each once.
        mic.push_entire_slice(&[0.5; 3 * crate::FRAME_LEN]).unwrap();
        until(&heard, 3);
        stop.store(true, Ordering::Release);
        thread.join().unwrap();
        assert_eq!(heard.load(Ordering::Acquire), 3);
    }

    struct Loop {
        sent: std::sync::Arc<std::sync::Mutex<Vec<f32>>>,
    }

    impl VirtualDevice for Loop {
        fn capture(&mut self, frame: &mut Frame) {
            frame.fill(0.5);
        }
        fn playback(&mut self, frame: &Frame) {
            self.sent.lock().unwrap().extend_from_slice(frame);
        }
    }

    #[test]
    fn virtual_device_runs_in_real_time() {
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let start = Instant::now();
        let io = AudioIo::start_virtual(
            Loop { sent: sent.clone() },
            |capture: &Frame, playback: &mut Frame| playback.copy_from_slice(capture),
        )
        .unwrap();
        // It runs: ten frames come out. A busy machine (a CI runner) can make
        // the device thread late, so this waits instead of counting what a
        // fixed sleep produced.
        let count = || sent.lock().unwrap().len() / crate::FRAME_LEN;
        while count() < 10 {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{} frames in 5 s",
                count()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(io);
        // In real time: never faster than one frame per 10 ms (a late device
        // skips ahead instead of catching up, so lateness only makes fewer).
        let elapsed = start.elapsed();
        let frames = count();
        let most = elapsed.as_millis() / 10 + 2;
        assert!(
            frames as u128 <= most,
            "{frames} frames in {elapsed:?}: faster than real time"
        );
        assert!(sent.lock().unwrap().iter().all(|s| *s == 0.5));
    }
}

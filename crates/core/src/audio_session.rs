//! A running audio session, for the mic test and for calls: open devices, the
//! voice engine, and a task that reports levels and statistics.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use twicecat_audio::{
    AudioIo, ChainSettings, DeepFilter, DeepFilterStatus, Frame, GateMode, IoConfig, IoEvent,
    IoStats, NoiseMode, NsLevel as AudioNsLevel, Outgoing, Realtime, VirtualDevice, VoiceControl,
    VoiceEngine, VoiceStats,
};

use crate::api::{
    AudioBackend, AudioSettings, AudioStats, CoreError, CoreEvent, EnhancerBackend, GpuBackend,
    GpuEnhancement, InputLevel, InputMode, NoiseSuppression, NsLevel, VirtualAudio,
};
use crate::gpu_enhancement;

/// 20 Hz.
const LEVEL_INTERVAL: Duration = Duration::from_millis(50);
/// In level ticks: 1 Hz.
const STATS_EVERY: u32 = 20;

/// DeepFilterNet runs as the chain's plugged enhancer, RNNoise until its model
/// is loaded (or when it is missing).
pub(crate) fn chain_settings(settings: &AudioSettings) -> ChainSettings {
    let p = &settings.processing;
    ChainSettings {
        echo_cancellation: p.echo_cancellation,
        high_pass: p.high_pass,
        auto_gain: p.auto_gain,
        auto_gain_max_db: p.auto_gain_max_db,
        noise: match p.noise_suppression {
            NoiseSuppression::Off => NoiseMode::Off,
            NoiseSuppression::WebRtc { level } => NoiseMode::WebRtc(match level {
                NsLevel::Low => AudioNsLevel::Low,
                NsLevel::Moderate => AudioNsLevel::Moderate,
                NsLevel::High => AudioNsLevel::High,
                NsLevel::VeryHigh => AudioNsLevel::VeryHigh,
            }),
            NoiseSuppression::RnNoise => NoiseMode::RnNoise,
            NoiseSuppression::DeepFilter { .. } => NoiseMode::Enhancer,
        },
        gate: match settings.input_mode {
            InputMode::VoiceActivity {
                automatic,
                threshold_db,
            } => GateMode::VoiceActivity {
                automatic,
                threshold_db,
            },
            InputMode::PushToTalk {
                release_delay_ms, ..
            } => GateMode::PushToTalk {
                release_ms: release_delay_ms,
            },
        },
        input_gain_db: settings.input_gain_db,
    }
}

/// What a session opens devices with; a change here means reopening.
pub(crate) fn io_config(settings: &AudioSettings, mode: Mode) -> IoConfig {
    let playback = mode != Mode::MicTest { loopback: false };
    IoConfig {
        capture: true,
        capture_optional: mode == Mode::Call,
        input_device: settings
            .input_device
            .as_ref()
            .map(|d| d.as_str().to_owned()),
        playback,
        output_device: settings
            .output_device
            .as_ref()
            .map(|d| d.as_str().to_owned()),
        echo_reference: playback
            && settings.processing.echo_cancellation
            && settings.processing.cancel_system_audio,
    }
}

/// The audio crate's messages are fixed text (no user data).
fn audio_error(e: twicecat_audio::AudioError) -> CoreError {
    CoreError::Audio(e.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The processed microphone is discarded, or played back with `loopback`.
    MicTest { loopback: bool },
    /// The processed microphone goes to the caller; remote audio comes in
    /// through sources.
    Call,
}

pub(crate) struct Virtual(pub(crate) Arc<dyn VirtualAudio>);

impl VirtualDevice for Virtual {
    fn capture(&mut self, frame: &mut Frame) {
        self.0.capture(frame);
    }
    fn playback(&mut self, frame: &Frame) {
        self.0.playback(frame);
    }
}

pub(crate) type Voice = Arc<Mutex<VoiceControl>>;

/// The control's methods only queue commands and never panic, so a poisoned
/// lock is used as it is.
pub(crate) fn voice_control(voice: &Voice) -> MutexGuard<'_, VoiceControl> {
    voice.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where other people's voices are cleaned: set by the call's cleaning manager,
/// reported in `AudioStats::remote_cleaning`.
pub(crate) type CleaningBackend = Arc<Mutex<Option<EnhancerBackend>>>;

#[derive(Default)]
struct EnhancerState {
    /// `(gpu, attenuation limit)` of the filter loaded or loading.
    wanted: Option<(bool, f32)>,
    status: Option<(DeepFilterStatus, Option<GpuBackend>)>,
    /// The load of `wanted` failed and was reported. Another GPU choice, or
    /// choosing DeepFilterNet again, tries once more.
    failed: bool,
}

impl EnhancerState {
    /// Returns false for a load that newer settings replaced.
    fn load_failed(&mut self, gpu: bool) -> bool {
        self.failed = matches!(self.wanted, Some((wanted, _)) if wanted == gpu);
        self.failed
    }

    fn running(&self) -> Option<EnhancerBackend> {
        self.status
            .as_ref()
            .map(|(status, gpu)| gpu_enhancement::running(status.get(), *gpu))
    }

    fn wants_gpu(&self) -> bool {
        matches!(self.wanted, Some((true, _)))
    }
}

/// Dropping it without [`AudioSession::stop`] also ends the reporting task,
/// which closes the devices.
pub(crate) struct AudioSession {
    control: Voice,
    mode: Mode,
    io_config: IoConfig,
    enhancer: Arc<Mutex<EnhancerState>>,
    remote_cleaning: CleaningBackend,
    events: mpsc::Sender<CoreEvent>,
    /// Set when the session lingers only to finish a cue: no more levels or
    /// stats are sent.
    closing: Arc<AtomicBool>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl AudioSession {
    /// For a call, the processed microphone is returned for sending; for a mic
    /// test it is drained here.
    pub(crate) async fn start(
        settings: &AudioSettings,
        mode: Mode,
        backend: &AudioBackend,
        events: mpsc::Sender<CoreEvent>,
    ) -> Result<(Self, Option<Outgoing>), CoreError> {
        let loopback = matches!(mode, Mode::MicTest { loopback: true });
        let io_config = io_config(settings, mode);
        let (engine, mut control, outgoing) = VoiceEngine::new(chain_settings(settings));
        control.set_loopback(loopback);
        control.set_master_volume(settings.output_volume_percent);
        let config = io_config.clone();
        let backend = backend.clone();
        let io = tokio::task::spawn_blocking(move || match backend {
            AudioBackend::System => AudioIo::start(config, engine),
            AudioBackend::Virtual(device) => AudioIo::start_virtual(Virtual(device), engine),
        })
        .await
        .map_err(|_| CoreError::Internal("audio start task failed".into()))?
        .map_err(audio_error)?;
        match &io.info().realtime {
            Realtime::Granted { priority } => {
                tracing::info!("audio processing runs at real-time priority {priority}")
            }
            Realtime::GrantedBy(class) => {
                tracing::info!("audio processing runs at real-time priority ({class})")
            }
            Realtime::Refused(why) => {
                tracing::warn!("audio processing runs at normal priority: {why}")
            }
            Realtime::NotRequested => {}
        }
        let control = Arc::new(Mutex::new(control));
        let (drain, handed_out) = match mode {
            Mode::MicTest { .. } => (Some(outgoing), None),
            Mode::Call => (None, Some(outgoing)),
        };
        let (stop_tx, stop_rx) = oneshot::channel();
        let enhancer = Arc::new(Mutex::new(EnhancerState::default()));
        let remote_cleaning = CleaningBackend::default();
        let closing = Arc::new(AtomicBool::new(false));
        let task = tokio::spawn(report(
            mode,
            io,
            drain,
            control.clone(),
            (enhancer.clone(), remote_cleaning.clone()),
            events.clone(),
            (stop_rx, closing.clone()),
        ));
        let session = Self {
            control,
            mode,
            io_config,
            enhancer,
            remote_cleaning,
            events,
            closing,
            stop: Some(stop_tx),
            task: Some(task),
        };
        session.load_enhancer(settings);
        Ok((session, handed_out))
    }

    /// Loads DeepFilterNet3 when the settings ask for it, on the GPU when they
    /// say so; RNNoise runs meanwhile, and stays if the model is missing. A new
    /// attenuation limit goes to the running filter; only the GPU choice
    /// reloads. A load superseded by newer settings is dropped.
    fn load_enhancer(&self, settings: &AudioSettings) {
        let NoiseSuppression::DeepFilter {
            attenuation_limit_db,
            gpu,
        } = settings.processing.noise_suppression
        else {
            let mut state = self.enhancer.lock().expect("enhancer lock");
            if state.failed {
                *state = EnhancerState::default();
            }
            return;
        };
        {
            let mut state = self.enhancer.lock().expect("enhancer lock");
            if let Some((loaded_gpu, limit)) = state.wanted
                && loaded_gpu == gpu
            {
                if limit != attenuation_limit_db {
                    state.wanted = Some((gpu, attenuation_limit_db));
                    let _ =
                        voice_control(&self.control).set_enhancer_attenuation(attenuation_limit_db);
                }
                return;
            }
            state.wanted = Some((gpu, attenuation_limit_db));
            state.status = None;
            state.failed = false;
        }
        let control = self.control.clone();
        let state = self.enhancer.clone();
        let events = self.events.clone();
        tokio::spawn(async move {
            let load = move || load_filter(gpu, attenuation_limit_db);
            let loaded = tokio::task::spawn_blocking(load).await.unwrap_or(Err(None));
            match loaded {
                Ok(loaded) => {
                    plug_in(
                        loaded,
                        (gpu, attenuation_limit_db),
                        &control,
                        &state,
                        &events,
                    )
                    .await;
                }
                Err(note) => {
                    if !state.lock().expect("enhancer lock").load_failed(gpu) {
                        return;
                    }
                    let mut message = "DeepFilterNet's model could not be loaded \
                                       (scripts/fetch-models.sh installs it); RNNoise is used instead"
                        .to_owned();
                    if let Some(note) = note {
                        message = format!("{message} ({note})");
                    }
                    let _ = events
                        .send(CoreEvent::Error(CoreError::Audio(message)))
                        .await;
                }
            }
        });
    }

    pub(crate) fn enhancer_running(&self) -> Option<EnhancerBackend> {
        self.enhancer.lock().expect("enhancer lock").running()
    }

    /// Returns false when the devices changed, so the caller must restart the
    /// session.
    pub(crate) fn apply(&self, settings: &AudioSettings) -> bool {
        if io_config(settings, self.mode) != self.io_config {
            return false;
        }
        {
            let mut control = voice_control(&self.control);
            control.configure(chain_settings(settings));
            control.set_master_volume(settings.output_volume_percent);
        }
        self.load_enhancer(settings);
        true
    }

    pub(crate) fn push_to_talk(&self, pressed: bool) {
        voice_control(&self.control).push_to_talk(pressed);
    }

    /// The meter keeps working.
    pub(crate) fn set_muted(&self, muted: bool) {
        voice_control(&self.control).set_muted(muted);
    }

    /// Keeps the devices open for the leave cue, but mutes the microphone and
    /// stops levels and stats, so nothing shows as transmitting.
    pub(crate) fn begin_closing(&self) {
        self.set_muted(true);
        self.closing.store(true, Ordering::Release);
    }

    pub(crate) fn set_deafened(&self, deafened: bool) {
        voice_control(&self.control).set_deafened(deafened);
    }

    pub(crate) fn voice(&self) -> Voice {
        self.control.clone()
    }

    pub(crate) fn remote_cleaning(&self) -> CleaningBackend {
        self.remote_cleaning.clone()
    }

    pub(crate) fn mode(&self) -> Mode {
        self.mode
    }

    /// Returns once the devices are closed.
    pub(crate) async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for AudioSession {
    /// Closes the stop channel, which ends the reporting task.
    fn drop(&mut self) {
        self.stop.take();
    }
}

/// Reports levels, stats and device problems, drains the unused outgoing stream (mic test), and
/// closes the devices at the end. On a blocking thread: closing joins the audio thread.
async fn report(
    mode: Mode,
    io: AudioIo,
    mut drain: Option<Outgoing>,
    control: Voice,
    (enhancer, remote_cleaning): (Arc<Mutex<EnhancerState>>, CleaningBackend),
    events: mpsc::Sender<CoreEvent>,
    (mut stop, closing): (oneshot::Receiver<()>, Arc<AtomicBool>),
) {
    let mut last_running = None;
    let mut ticker = tokio::time::interval(LEVEL_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ticks = 0_u32;
    let mut scratch = twicecat_audio::SILENCE;
    let mut last_io = io.stats();
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = ticker.tick() => {}
        }
        if let Some(outgoing) = drain.as_mut() {
            while outgoing.pop_frame(&mut scratch) {}
        }
        if closing.load(Ordering::Acquire) {
            continue;
        }
        while let Some(event) = io.try_event() {
            if matches!(event, IoEvent::Stopped(_)) && mode != Mode::Call {
                let _ = events.send(CoreEvent::MicTest(None)).await;
            }
            let Some(error) = device_error(event) else {
                continue;
            };
            if events.send(CoreEvent::Error(error)).await.is_err() {
                break;
            }
        }
        let (meters, stats) = {
            let mut control = voice_control(&control);
            let meters = control.meters();
            ticks += 1;
            let stats = ticks.is_multiple_of(STATS_EVERY).then(|| control.stats());
            (meters, stats)
        };
        let level = CoreEvent::InputLevel(InputLevel {
            rms_db: meters.input_rms_db,
            peak_db: meters.input_peak_db,
            transmitting: meters.transmitting,
        });
        if events.send(level).await.is_err() {
            break;
        }
        if let Some(s) = stats {
            let now = io.stats();
            let stats = CoreEvent::AudioStats(AudioStats {
                max_wake_us: u32::try_from(io.take_recent_max_wake_us()).unwrap_or(u32::MAX),
                remote_cleaning: remote_cleaning.lock().ok().and_then(|r| *r),
                ..audio_stats(&s, &now, &last_io)
            });
            last_io = now;
            if events.send(stats).await.is_err() {
                break;
            }
            // A GPU filter that fell back to the CPU; the load itself is
            // announced where it completes.
            let (running, wants_gpu) = {
                let state = enhancer.lock().expect("enhancer lock");
                (state.running(), state.wants_gpu())
            };
            if wants_gpu
                && last_running.is_some()
                && running.is_some()
                && running != last_running
                && events.send(gpu_event(running)).await.is_err()
            {
                break;
            }
            last_running = running;
        }
    }
    let _ = tokio::task::spawn_blocking(move || drop(io)).await;
}

/// What to tell the person; a move to another device is only logged.
fn device_error(event: IoEvent) -> Option<CoreError> {
    let text = match event {
        IoEvent::FellBackToDefault { .. } => {
            "the chosen audio device is missing; using the default"
        }
        IoEvent::StreamError { input: true, .. } => "the microphone stream failed",
        IoEvent::StreamError { input: false, .. } => "the playback stream failed",
        IoEvent::Switched { input, device } => {
            tracing::info!(
                "audio {} moved to {}",
                if input { "input" } else { "output" },
                device.device_name
            );
            return None;
        }
        IoEvent::Stopped(e) => return Some(audio_error(e)),
    };
    Some(CoreError::Audio(text.into()))
}

/// The engine's numbers, and the counters since `last`.
fn audio_stats(engine: &VoiceStats, now: &IoStats, last: &IoStats) -> AudioStats {
    let since = |now: u64, then: u64| u32::try_from(now.saturating_sub(then)).unwrap_or(u32::MAX);
    AudioStats {
        echo_return_loss_enhancement_db: engine.chain.erle_db,
        residual_echo_likelihood: engine.chain.residual_echo_likelihood,
        echo_delay_ms: engine.chain.delay_ms,
        processing_us: engine.processing_us,
        late_wakes: since(now.late_wakes, last.late_wakes),
        max_wake_us: 0,
        capture_overruns: since(now.capture_overruns, last.capture_overruns),
        playback_underruns: since(now.playback_underruns, last.playback_underruns),
        remote_cleaning: None,
    }
}

fn gpu_event(running: Option<EnhancerBackend>) -> CoreEvent {
    CoreEvent::GpuEnhancement(GpuEnhancement {
        available: gpu_enhancement::probed().unwrap_or_default(),
        running,
    })
}

struct LoadedFilter {
    filter: DeepFilter,
    backend: Option<GpuBackend>,
    /// Why it runs on the CPU although the GPU was asked for.
    note: Option<String>,
}

/// Blocks. An error holds why the GPU could not be used, if it was asked for.
fn load_filter(gpu: bool, attenuation_limit_db: f32) -> Result<LoadedFilter, Option<String>> {
    let dir = twicecat_audio::default_model_dir().ok_or(None)?;
    let mut note = None;
    if gpu {
        match gpu_enhancement::load(&dir, attenuation_limit_db) {
            Ok((filter, backend)) => {
                return Ok(LoadedFilter {
                    filter,
                    backend,
                    note,
                });
            }
            Err(reason) => note = Some(reason),
        }
    }
    match DeepFilter::load(&dir, attenuation_limit_db) {
        Ok(filter) => Ok(LoadedFilter {
            filter,
            backend: None,
            note,
        }),
        Err(_) => Err(note),
    }
}

/// Hands a filter loaded for `(gpu, attenuation limit)` to the voice engine,
/// unless newer settings superseded it.
async fn plug_in(
    LoadedFilter {
        filter,
        backend,
        note,
    }: LoadedFilter,
    (gpu, loaded_limit): (bool, f32),
    control: &Voice,
    state: &Mutex<EnhancerState>,
    events: &mpsc::Sender<CoreEvent>,
) {
    let status = filter.status();
    let current_limit = {
        let mut state = state.lock().expect("enhancer lock");
        match state.wanted {
            Some((wanted_gpu, limit)) if wanted_gpu == gpu => {
                state.status = Some((status.clone(), backend));
                Some(limit)
            }
            _ => None,
        }
    };
    let Some(limit) = current_limit else {
        let _ = tokio::task::spawn_blocking(move || drop(filter)).await;
        return;
    };
    {
        let mut control = voice_control(control);
        let _ = control.set_enhancer(Some(Box::new(filter)));
        if limit != loaded_limit {
            let _ = control.set_enhancer_attenuation(limit);
        }
    }
    if let Some(note) = note {
        let message = format!("{note}; DeepFilterNet runs on the CPU");
        let _ = events
            .send(CoreEvent::Error(CoreError::Audio(message)))
            .await;
    }
    if gpu {
        let running = gpu_enhancement::running(status.get(), backend);
        let _ = events.send(gpu_event(Some(running))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{AudioDeviceId, AudioProcessing};

    #[test]
    fn settings_map_onto_the_chain() {
        let settings = AudioSettings {
            processing: AudioProcessing {
                echo_cancellation: false,
                noise_suppression: NoiseSuppression::WebRtc {
                    level: NsLevel::High,
                },
                auto_gain: false,
                auto_gain_max_db: 30.0,
                high_pass: true,
                cancel_system_audio: false,
            },
            input_mode: InputMode::PushToTalk {
                release_delay_ms: 300,
                toggle: true,
            },
            input_gain_db: 4.0,
            ..AudioSettings::default()
        };
        let chain = chain_settings(&settings);
        assert!(!chain.echo_cancellation && chain.high_pass && !chain.auto_gain);
        assert_eq!(chain.noise, NoiseMode::WebRtc(AudioNsLevel::High));
        // Toggling is the app's: the gate follows presses either way.
        assert_eq!(chain.gate, GateMode::PushToTalk { release_ms: 300 });
        assert_eq!(chain.input_gain_db, 4.0);
    }

    #[test]
    fn deep_filter_runs_as_the_enhancer() {
        let mut settings = AudioSettings::default();
        settings.processing.noise_suppression = NoiseSuppression::DeepFilter {
            attenuation_limit_db: 40.0,
            gpu: false,
        };
        assert_eq!(chain_settings(&settings).noise, NoiseMode::Enhancer);
        settings.processing.noise_suppression = NoiseSuppression::RnNoise;
        assert_eq!(chain_settings(&settings).noise, NoiseMode::RnNoise);
    }

    #[test]
    fn device_changes_need_a_restart() {
        let a = AudioSettings::default();
        let b = AudioSettings {
            input_device: Some(AudioDeviceId::from("pipewire:mic")),
            ..AudioSettings::default()
        };
        assert_ne!(io_config(&a, Mode::Call), io_config(&b, Mode::Call));
        let c = AudioSettings {
            input_gain_db: 6.0,
            ..AudioSettings::default()
        };
        assert_eq!(io_config(&a, Mode::Call), io_config(&c, Mode::Call));
    }

    #[test]
    fn a_call_goes_on_without_a_microphone_but_a_mic_test_needs_one() {
        let s = AudioSettings::default();
        assert!(io_config(&s, Mode::Call).capture_optional);
        for loopback in [false, true] {
            let config = io_config(&s, Mode::MicTest { loopback });
            assert!(config.capture && !config.capture_optional);
            assert_eq!(config.playback, loopback);
        }
    }

    #[test]
    fn a_failed_model_load_is_not_tried_again_for_the_same_choice() {
        let mut state = EnhancerState {
            wanted: Some((true, 100.0)),
            ..EnhancerState::default()
        };
        assert!(!state.load_failed(false), "a newer choice is loading");
        assert_eq!(state.wanted, Some((true, 100.0)));
        assert!(state.load_failed(true));
        assert_eq!(state.wanted, Some((true, 100.0)), "still remembered");
    }

    #[test]
    fn system_audio_is_cancelled_only_with_echo_cancellation_and_playback() {
        let mut s = AudioSettings::default();
        assert!(!io_config(&s, Mode::Call).echo_reference, "off by default");
        s.processing.cancel_system_audio = true;
        assert!(io_config(&s, Mode::Call).echo_reference);
        assert!(
            !io_config(&s, Mode::MicTest { loopback: false }).echo_reference,
            "mic test without playback"
        );
        s.processing.echo_cancellation = false;
        assert!(!io_config(&s, Mode::Call).echo_reference);
    }
}

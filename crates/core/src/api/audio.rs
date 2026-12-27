//! Audio devices, settings, levels and statistics.
//!
//! [`AudioSettings`] is also the on-disk format of `call_settings.json` (inside
//! a versioned wrapper): renaming a field or variant needs a settings version
//! bump.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::call::SoundSource;
use super::types::{UserId, string_newtype};

/// Enough for a quiet microphone's speech, without lifting a silent room as far
/// as AGC2's own 50 dB would.
const DEFAULT_AUTO_GAIN_MAX_DB: f32 = 30.0;

string_newtype!(
    /// Named by the platform's audio system; only meaningful on this machine.
    AudioDeviceId
);

/// Samples in one 10 ms frame, 48 kHz mono.
pub const AUDIO_FRAME_LEN: usize = 480;

/// A software microphone and speakers for [`AudioBackend::Virtual`] (tests,
/// bots, headless use). Called every 10 ms from the audio thread, in real time:
/// do not block.
pub trait VirtualAudio: Send + Sync + 'static {
    /// Fills one frame, samples in -1..=1.
    fn capture(&self, frame: &mut [f32; AUDIO_FRAME_LEN]);
    fn playback(&self, frame: &[f32; AUDIO_FRAME_LEN]);
}

#[derive(Clone, Default)]
pub enum AudioBackend {
    #[default]
    System,
    Virtual(Arc<dyn VirtualAudio>),
}

impl std::fmt::Debug for AudioBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::System => f.write_str("System"),
            Self::Virtual(_) => f.write_str("Virtual"),
        }
    }
}

/// Cleaning other people's voices with DeepFilterNet3 on this device, each
/// before it is mixed. Costs CPU and about 30 ms of delay per cleaned voice;
/// music shared through a microphone is treated as noise.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteCleaning {
    pub enabled: bool,
    /// 0..=100, as in [`NoiseSuppression::DeepFilter`].
    pub attenuation_limit_db: f32,
    pub skip_cleaned: SkipCleaned,
    /// Opt-in; offer it when [`GpuEnhancement::available`] lists a backend. A
    /// GPU cleans every voice given a filter in one call per frame. The CPU
    /// cleans instead, at most [`limits::CLEANED_VOICES`] at once, when no GPU
    /// starts, or one fails or falls behind ([`AudioStats::remote_cleaning`]
    /// says which).
    pub gpu: bool,
}

impl Default for RemoteCleaning {
    fn default() -> Self {
        Self {
            enabled: false,
            attenuation_limit_db: defaults::DF_ATTENUATION_DB,
            skip_cleaned: SkipCleaned::default(),
            gpu: false,
        }
    }
}

/// Which voices [`RemoteCleaning`] leaves alone because their sender's device
/// cleans them already: Twicecat announces its suppressor
/// ([`CleaningAnnouncement`]), LiveKit's web and mobile clients flag their
/// tracks. The per-person choice wins over this.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipCleaned {
    /// Voices cleaned by a neural suppressor (RNNoise, DeepFilterNet, Krisp):
    /// cleaning them again gains little.
    #[default]
    Neural,
    /// Also voices with a classic suppressor (WebRTC's, a browser's), which
    /// leaves more noise.
    AnySuppressor,
    /// Clean every voice, whatever its sender says.
    Never,
}

/// What others in a call learn about your microphone's cleaning, so their
/// Twicecat need not clean your voice again.
///
/// Privacy: sent as a LiveKit data message that everyone in the call and the
/// operator of the SFU can see.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CleaningAnnouncement {
    pub enabled: bool,
    /// The microphone is cleaned before Twicecat (NVIDIA Broadcast, a Krisp
    /// app, a headset): announced as cleaned by a neural suppressor, whatever
    /// [`AudioProcessing::noise_suppression`] says.
    pub cleaned_outside: bool,
}

impl Default for CleaningAnnouncement {
    fn default() -> Self {
        Self {
            enabled: true,
            cleaned_outside: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceCleaning {
    /// As the global switch says; not stored.
    #[default]
    Automatic,
    /// Clean it whenever cleaning is on, before others when too many talk at
    /// once.
    Always,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: AudioDeviceId,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioDevices {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
}

/// Strength of WebRTC's noise suppressor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NsLevel {
    /// About 6 dB.
    Low,
    /// About 12 dB.
    Moderate,
    /// About 18 dB.
    High,
    /// About 21 dB.
    VeryHigh,
}

/// Which noise suppressor runs on the microphone: exactly one, or none.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum NoiseSuppression {
    Off,
    /// Spectral and cheap.
    WebRtc {
        level: NsLevel,
    },
    /// A small neural network, light on battery.
    RnNoise,
    /// Best quality, more CPU. Falls back to RNNoise when its model is not
    /// installed.
    DeepFilter {
        /// In dB, 0..=100; higher removes more.
        attenuation_limit_db: f32,
        /// Opt-in; offer it only when [`GpuEnhancement::available`] lists a
        /// backend. Same model and output. The CPU runs instead when no GPU
        /// starts, or one fails or falls behind ([`GpuEnhancement::running`]).
        #[serde(default)]
        gpu: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuBackend {
    /// NVIDIA.
    Cuda,
    /// NVIDIA.
    TensorRt,
    /// Any vendor: Vulkan on Linux, Direct3D 12 on Windows, Metal on macOS.
    WebGpu,
    /// Any DirectX 12 GPU (Windows).
    DirectMl,
    /// Apple's GPU and Neural Engine (macOS).
    CoreMl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum EnhancerBackend {
    /// As asked, or because no GPU backend started.
    Cpu,
    Gpu {
        backend: GpuBackend,
    },
    /// The GPU failed (a driver error, a lost device).
    CpuAfterGpuError,
    /// The GPU kept missing its deadline (a game may be using it). The
    /// microphone's filter tries it again after 30 s, then waits twice as long
    /// after each try that falls behind (at most 5 min).
    CpuAfterGpuTooSlow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GpuEnhancement {
    /// Backends that started here. Empty without a usable GPU, its runtime or
    /// the GPU model, or in a build without GPU support.
    pub available: Vec<GpuBackend>,
    /// `None` while DeepFilterNet3 does not run.
    pub running: Option<EnhancerBackend>,
}

/// Microphone processing before sending, in this order: high-pass, echo
/// cancellation, noise suppression, automatic gain.
///
/// The stages are independent and run together, but only one noise suppressor
/// does. Processing outside Twicecat (NVIDIA Broadcast, a virtual PipeWire
/// source) is not detected: ours runs on top of it unless turned off here.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioProcessing {
    /// AEC3.
    pub echo_cancellation: bool,
    pub noise_suppression: NoiseSuppression,
    /// AGC2.
    pub auto_gain: bool,
    /// In dB, 1..=50 (AGC2's `max_gain_db`).
    pub auto_gain_max_db: f32,
    pub high_pass: bool,
    /// Also cancel other applications' sound (a game, a video): the reference
    /// is then everything the output device plays, not only the call. Needs
    /// `echo_cancellation`; Linux with PipeWire, and Windows.
    pub cancel_system_audio: bool,
}

impl Default for AudioProcessing {
    fn default() -> Self {
        Self {
            echo_cancellation: true,
            noise_suppression: NoiseSuppression::RnNoise,
            auto_gain: true,
            auto_gain_max_db: DEFAULT_AUTO_GAIN_MAX_DB,
            high_pass: true,
            cancel_system_audio: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum InputMode {
    VoiceActivity {
        /// Pick the threshold from the noise floor.
        automatic: bool,
        /// In dBFS, -100..=0; used when not automatic.
        threshold_db: f32,
    },
    /// Transmit while the key is held, or with `toggle` from one press to the
    /// next.
    PushToTalk {
        /// Keep transmitting this long after release (0..=2000).
        release_delay_ms: u32,
        /// The app turns presses into on and off; the gate still follows
        /// [`Command::PushToTalk`](super::Command::PushToTalk).
        #[serde(default)]
        toggle: bool,
    },
}

/// What push-to-talk listens to. Parsed by `twicecat-ptt`, only stored here;
/// kept when the input mode changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PushToTalkBindings {
    /// global-hotkey syntax: modifiers, then one key (`ctrl+shift+KeyT`,
    /// `F13`).
    pub key: Option<String>,
    /// `middle`, `back`, `forward`, or the system's own number (`button12`).
    pub mouse_button: Option<String>,
    /// By position (`south`, `left_thumb`, `right_trigger2`).
    pub gamepad_button: Option<String>,
}

/// All persistent audio settings. The core clamps them
/// ([`AudioSettings::validated`]) and echoes the effective value. A field
/// missing from an older file reads as its default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// `None` follows the system default, here and for the output.
    pub input_device: Option<AudioDeviceId>,
    pub output_device: Option<AudioDeviceId>,
    pub processing: AudioProcessing,
    pub input_mode: InputMode,
    pub push_to_talk: PushToTalkBindings,
    /// Gain after processing, -20..=20.
    pub input_gain_db: f32,
    /// 0..=200.
    pub output_volume_percent: u16,
    /// Opus bitrate of the microphone track, 16..=510.
    pub voice_bitrate_kbps: u16,
    /// Volume of each user's voice, percent (0..=200); 100 is not stored.
    pub user_volumes: BTreeMap<UserId, u16>,
    /// The same for the sound of their screen shares.
    pub user_share_volumes: BTreeMap<UserId, u16>,
    pub remote_cleaning: RemoteCleaning,
    /// Absent: automatic.
    pub user_cleaning: BTreeMap<UserId, VoiceCleaning>,
    pub announce_cleaning: CleaningAnnouncement,
    /// Play a ringtone, at the master volume, while a direct call rings.
    pub ringtone: bool,
    pub call_sounds: CallSounds,
}

/// The cues played in a call, mixed into its playback so the echo canceller
/// hears them. They play whatever the microphone state.
///
/// They are never sent to the room, but with echo cancellation off the
/// microphone can pick them up from speakers; with it on, a faint trace of the
/// join cue can leak before the canceller has converged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CallSounds {
    /// When off no cue plays; on its own it plays the cue for joining a call.
    pub enabled: bool,
    /// Also when another person joins.
    pub others_joining: bool,
    /// Also when you leave.
    pub leaving: bool,
    /// 0..=100, on top of the master volume.
    pub volume_percent: u16,
}

impl Default for CallSounds {
    fn default() -> Self {
        Self {
            enabled: true,
            others_joining: true,
            leaving: true,
            volume_percent: 60,
        }
    }
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            input_device: None,
            output_device: None,
            processing: AudioProcessing::default(),
            input_mode: InputMode::VoiceActivity {
                automatic: true,
                threshold_db: defaults::VAD_THRESHOLD_DB,
            },
            push_to_talk: PushToTalkBindings::default(),
            input_gain_db: 0.0,
            output_volume_percent: 100,
            // Near-transparent for Opus voice; Discord's default is 64 too.
            voice_bitrate_kbps: 64,
            user_volumes: BTreeMap::new(),
            user_share_volumes: BTreeMap::new(),
            remote_cleaning: RemoteCleaning::default(),
            user_cleaning: BTreeMap::new(),
            announce_cleaning: CleaningAnnouncement::default(),
            ringtone: true,
            call_sounds: CallSounds::default(),
        }
    }
}

pub mod defaults {
    pub const VAD_THRESHOLD_DB: f32 = -50.0;
    /// Long enough that word endings are not cut.
    pub const PTT_RELEASE_DELAY_MS: u32 = 200;
    /// Limits nothing: DeepFilterNet removes all it can.
    pub const DF_ATTENUATION_DB: f32 = super::limits::DF_ATTENUATION_DB.1;
}

/// Bounds enforced by [`AudioSettings::validated`].
pub mod limits {
    pub const INPUT_GAIN_DB: (f32, f32) = (-20.0, 20.0);
    pub const VAD_THRESHOLD_DB: (f32, f32) = (-100.0, 0.0);
    pub const PTT_RELEASE_DELAY_MS: u32 = 2000;
    pub const VOLUME_PERCENT: u16 = 200;
    /// The mixer plays a cue at 100 at most.
    pub const CALL_SOUNDS_VOLUME_PERCENT: u16 = 100;
    /// Opus' range for 48 kHz voice.
    pub const VOICE_BITRATE_KBPS: (u16, u16) = (16, 510);
    /// AGC2 needs more than 0.
    pub const AUTO_GAIN_MAX_DB: (f32, f32) = (1.0, 50.0);
    pub const DF_ATTENUATION_DB: (f32, f32) = (0.0, 100.0);
    /// In bytes.
    pub const PTT_BINDING_LEN: usize = 64;
    /// Remote voices cleaned at once on the CPU; quiet voices' filters rest. A
    /// running filter costs about 0.3 ms per 10 ms frame on a desktop
    /// performance core and 0.55 ms on an efficiency core, on the audio thread.
    pub const CLEANED_VOICES: usize = 4;
    /// Remote voices given a filter in one call, bounded by memory and the time
    /// to make each.
    pub const CLEANING_FILTERS: usize = 16;
}

/// NaN becomes `fallback`.
fn clamp_f32(v: f32, (lo, hi): (f32, f32), fallback: f32) -> f32 {
    if v.is_nan() {
        fallback
    } else {
        v.clamp(lo, hi)
    }
}

impl AudioSettings {
    /// Returns these settings with every value clamped into its range (see
    /// [`limits`]). NaN values fall back to the default.
    ///
    /// ```
    /// use twicecat_core::api::AudioSettings;
    /// let s = AudioSettings { input_gain_db: 99.0, ..AudioSettings::default() };
    /// assert_eq!(s.validated().input_gain_db, 20.0);
    /// ```
    pub fn validated(mut self) -> Self {
        let defaults = Self::default();
        self.input_gain_db = clamp_f32(
            self.input_gain_db,
            limits::INPUT_GAIN_DB,
            defaults.input_gain_db,
        );
        self.output_volume_percent = self.output_volume_percent.min(limits::VOLUME_PERCENT);
        self.call_sounds.volume_percent = self
            .call_sounds
            .volume_percent
            .min(limits::CALL_SOUNDS_VOLUME_PERCENT);
        let (lo, hi) = limits::VOICE_BITRATE_KBPS;
        self.voice_bitrate_kbps = self.voice_bitrate_kbps.clamp(lo, hi);
        for volumes in [&mut self.user_volumes, &mut self.user_share_volumes] {
            for volume in volumes.values_mut() {
                *volume = (*volume).min(limits::VOLUME_PERCENT);
            }
            // 100 % is the default; storing it would only grow the file.
            volumes.retain(|_, v| *v != 100);
        }
        self.remote_cleaning.attenuation_limit_db = clamp_f32(
            self.remote_cleaning.attenuation_limit_db,
            limits::DF_ATTENUATION_DB,
            defaults::DF_ATTENUATION_DB,
        );
        self.user_cleaning
            .retain(|_, c| *c != VoiceCleaning::Automatic);
        match &mut self.input_mode {
            InputMode::VoiceActivity { threshold_db, .. } => {
                *threshold_db = clamp_f32(*threshold_db, limits::VAD_THRESHOLD_DB, -50.0);
            }
            InputMode::PushToTalk {
                release_delay_ms, ..
            } => {
                *release_delay_ms = (*release_delay_ms).min(limits::PTT_RELEASE_DELAY_MS);
            }
        }
        // Bindings are short ASCII names; anything else is dropped.
        for binding in [
            &mut self.push_to_talk.key,
            &mut self.push_to_talk.mouse_button,
            &mut self.push_to_talk.gamepad_button,
        ] {
            if binding.as_ref().is_some_and(|b| {
                b.is_empty()
                    || b.len() > limits::PTT_BINDING_LEN
                    || !b.bytes().all(|c| c.is_ascii_graphic())
            }) {
                *binding = None;
            }
        }
        self.processing.auto_gain_max_db = clamp_f32(
            self.processing.auto_gain_max_db,
            limits::AUTO_GAIN_MAX_DB,
            DEFAULT_AUTO_GAIN_MAX_DB,
        );
        if let NoiseSuppression::DeepFilter {
            attenuation_limit_db,
            ..
        } = &mut self.processing.noise_suppression
        {
            *attenuation_limit_db = clamp_f32(
                *attenuation_limit_db,
                limits::DF_ATTENUATION_DB,
                defaults::DF_ATTENUATION_DB,
            );
        }
        self
    }

    pub fn user_volume(&self, user: &UserId) -> u16 {
        self.user_volumes.get(user).copied().unwrap_or(100)
    }

    pub fn user_share_volume(&self, user: &UserId) -> u16 {
        self.user_share_volumes.get(user).copied().unwrap_or(100)
    }

    pub fn volumes_of(&self, source: SoundSource) -> &BTreeMap<UserId, u16> {
        match source {
            SoundSource::Voice => &self.user_volumes,
            SoundSource::ScreenShare => &self.user_share_volumes,
        }
    }

    pub fn volumes_of_mut(&mut self, source: SoundSource) -> &mut BTreeMap<UserId, u16> {
        match source {
            SoundSource::Voice => &mut self.user_volumes,
            SoundSource::ScreenShare => &mut self.user_share_volumes,
        }
    }

    /// The default, 100 %, is not stored.
    pub fn set_user_volume(&mut self, user: &UserId, source: SoundSource, percent: u16) {
        let volumes = self.volumes_of_mut(source);
        if percent == 100 {
            volumes.remove(user);
        } else {
            volumes.insert(user.clone(), percent);
        }
    }

    pub fn user_cleaning(&self, user: &UserId) -> VoiceCleaning {
        self.user_cleaning.get(user).copied().unwrap_or_default()
    }

    /// The default, automatic, is not stored.
    pub fn set_user_cleaning(&mut self, user: &UserId, cleaning: VoiceCleaning) {
        if cleaning == VoiceCleaning::Automatic {
            self.user_cleaning.remove(user);
        } else {
            self.user_cleaning.insert(user.clone(), cleaning);
        }
    }
}

/// Microphone level after processing, about 20 Hz while the microphone is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputLevel {
    pub rms_db: f32,
    pub peak_db: f32,
    /// The gate is open (voice activity or push-to-talk): audio is sent.
    pub transmitting: bool,
}

/// Sent about once a second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioStats {
    /// `None` when echo cancellation does not run.
    pub echo_return_loss_enhancement_db: Option<f32>,
    /// Likelihood that echo is still audible (0..=1).
    pub residual_echo_likelihood: Option<f32>,
    /// Estimated delay between playback and its echo.
    pub echo_delay_ms: Option<u32>,
    /// Mean time per 10 ms frame, microseconds.
    pub processing_us: u32,
    /// Since the previous stats: times processing started more than 1 ms after
    /// a microphone frame was complete (real-time priority keeps this at 0).
    pub late_wakes: u32,
    /// Since the previous stats: the longest such wait, microseconds.
    pub max_wake_us: u32,
    /// Since the previous stats: microphone samples lost because processing
    /// fell behind (others hear a gap).
    pub capture_overruns: u32,
    /// Since the previous stats: samples the speakers wanted and did not get
    /// (heard as a click).
    pub playback_underruns: u32,
    /// `None` while no other voice is cleaned.
    pub remote_cleaning: Option<EnhancerBackend>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_within_limits() {
        let d = AudioSettings::default();
        assert_eq!(d.clone().validated(), d);
    }

    #[test]
    fn validated_clamps_every_field() {
        let mut user_volumes = BTreeMap::new();
        user_volumes.insert(UserId::from("@loud:x"), 900);
        user_volumes.insert(UserId::from("@same:x"), 100);
        let mut user_cleaning = BTreeMap::new();
        user_cleaning.insert(UserId::from("@noisy:x"), VoiceCleaning::Always);
        user_cleaning.insert(UserId::from("@plain:x"), VoiceCleaning::Automatic);
        let user_share_volumes = BTreeMap::from([
            (UserId::from("@game:x"), 300),
            (UserId::from("@same:x"), 100),
        ]);
        let s = AudioSettings {
            input_gain_db: -99.0,
            output_volume_percent: 500,
            call_sounds: CallSounds {
                volume_percent: 500,
                ..CallSounds::default()
            },
            voice_bitrate_kbps: 2,
            user_volumes,
            user_share_volumes,
            user_cleaning,
            remote_cleaning: RemoteCleaning {
                enabled: true,
                attenuation_limit_db: f32::NAN,
                ..RemoteCleaning::default()
            },
            input_mode: InputMode::PushToTalk {
                release_delay_ms: 60_000,
                toggle: true,
            },
            processing: AudioProcessing {
                noise_suppression: NoiseSuppression::DeepFilter {
                    attenuation_limit_db: 500.0,
                    gpu: true,
                },
                auto_gain_max_db: 0.0,
                ..AudioProcessing::default()
            },
            ..AudioSettings::default()
        }
        .validated();
        assert_eq!(s.input_gain_db, -20.0);
        assert_eq!(s.processing.auto_gain_max_db, 1.0, "AGC2 refuses 0");
        assert_eq!(s.output_volume_percent, 200);
        assert_eq!(
            s.call_sounds.volume_percent, 100,
            "a cue never plays above 100"
        );
        assert_eq!(s.voice_bitrate_kbps, 16);
        assert_eq!(s.user_volume(&UserId::from("@loud:x")), 200);
        assert!(!s.user_volumes.contains_key(&UserId::from("@same:x")));
        assert_eq!(s.user_volume(&UserId::from("@same:x")), 100);
        assert_eq!(s.user_share_volume(&UserId::from("@game:x")), 200);
        assert_eq!(s.user_share_volumes.len(), 1, "100 % is not stored");
        assert_eq!(s.remote_cleaning.attenuation_limit_db, 100.0);
        assert_eq!(
            s.user_cleaning(&UserId::from("@noisy:x")),
            VoiceCleaning::Always
        );
        assert_eq!(
            s.user_cleaning.len(),
            1,
            "automatic is the default, not stored"
        );
        assert_eq!(
            s.input_mode,
            InputMode::PushToTalk {
                release_delay_ms: 2000,
                toggle: true,
            }
        );
        assert_eq!(
            s.processing.noise_suppression,
            NoiseSuppression::DeepFilter {
                attenuation_limit_db: 100.0,
                gpu: true,
            }
        );
    }

    #[test]
    fn call_sounds_default_to_all_on_at_60_percent() {
        let sounds = CallSounds::default();
        assert!(sounds.enabled && sounds.others_joining && sounds.leaving);
        assert_eq!(sounds.volume_percent, 60);
        assert_eq!(AudioSettings::default().call_sounds, sounds);
    }

    #[test]
    fn call_sounds_missing_or_partial_read_as_the_defaults() {
        let s: AudioSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(s.call_sounds, CallSounds::default());
        let s: AudioSettings =
            serde_json::from_value(serde_json::json!({ "call_sounds": { "leaving": false } }))
                .unwrap();
        assert!(!s.call_sounds.leaving);
        assert!(s.call_sounds.enabled && s.call_sounds.others_joining);
        assert_eq!(s.call_sounds.volume_percent, 60);
    }

    #[test]
    fn the_call_sounds_volume_is_clamped() {
        let s = AudioSettings {
            call_sounds: CallSounds {
                volume_percent: 900,
                ..CallSounds::default()
            },
            ..AudioSettings::default()
        }
        .validated();
        assert_eq!(
            s.call_sounds.volume_percent,
            limits::CALL_SOUNDS_VOLUME_PERCENT
        );
    }

    #[test]
    fn deep_filter_settings_saved_before_the_gpu_option_load_on_the_cpu() {
        let old = serde_json::json!({ "processing": { "noise_suppression": {
            "kind": "deep_filter", "attenuation_limit_db": 30.0 } } });
        let s: AudioSettings = serde_json::from_value(old).unwrap();
        assert_eq!(
            s.processing.noise_suppression,
            NoiseSuppression::DeepFilter {
                attenuation_limit_db: 30.0,
                gpu: false,
            }
        );
    }

    #[test]
    fn validated_drops_malformed_push_to_talk_bindings() {
        let keep = PushToTalkBindings {
            key: Some("ctrl+shift+KeyT".into()),
            mouse_button: Some("back".into()),
            gamepad_button: Some("left_thumb".into()),
        };
        let s = AudioSettings {
            push_to_talk: keep.clone(),
            ..AudioSettings::default()
        };
        assert_eq!(s.validated().push_to_talk, keep, "valid bindings stay");
        for bad in ["", "ctrl+ KeyT", "ctrl+\u{202e}KeyT", &"F".repeat(65)] {
            let s = AudioSettings {
                push_to_talk: PushToTalkBindings {
                    key: Some(bad.to_owned()),
                    mouse_button: Some(bad.to_owned()),
                    gamepad_button: Some(bad.to_owned()),
                },
                ..AudioSettings::default()
            }
            .validated();
            assert_eq!(s.push_to_talk, PushToTalkBindings::default(), "{bad:?}");
        }
    }

    #[test]
    fn bindings_written_before_the_mouse_button_still_load() {
        let old =
            serde_json::json!({ "push_to_talk": { "key": "F13", "gamepad_button": "south" } });
        let s: AudioSettings = serde_json::from_value(old).unwrap();
        assert_eq!(
            s.push_to_talk,
            PushToTalkBindings {
                key: Some("F13".into()),
                mouse_button: None,
                gamepad_button: Some("south".into()),
            }
        );
    }

    #[test]
    fn settings_without_bindings_still_load() {
        let old = serde_json::json!({ "input_mode": { "kind": "push_to_talk", "release_delay_ms": 200 } });
        let s: AudioSettings = serde_json::from_value(old).unwrap();
        assert_eq!(s.push_to_talk, PushToTalkBindings::default());
        assert_eq!(
            s.input_mode,
            InputMode::PushToTalk {
                release_delay_ms: 200,
                toggle: false,
            },
            "written before toggle-to-talk: push-to-talk"
        );
    }

    #[test]
    fn toggle_to_talk_round_trips() {
        let mode = InputMode::PushToTalk {
            release_delay_ms: 150,
            toggle: true,
        };
        let json = serde_json::to_value(mode).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "kind": "push_to_talk", "release_delay_ms": 150, "toggle": true })
        );
        assert_eq!(serde_json::from_value::<InputMode>(json).unwrap(), mode);
    }

    #[test]
    fn validated_replaces_nan() {
        let s = AudioSettings {
            input_gain_db: f32::NAN,
            input_mode: InputMode::VoiceActivity {
                automatic: false,
                threshold_db: f32::NAN,
            },
            processing: AudioProcessing {
                auto_gain_max_db: f32::NAN,
                ..AudioProcessing::default()
            },
            ..AudioSettings::default()
        }
        .validated();
        assert_eq!(s.input_gain_db, 0.0);
        assert_eq!(s.processing.auto_gain_max_db, 30.0);
        assert_eq!(
            s.input_mode,
            InputMode::VoiceActivity {
                automatic: false,
                threshold_db: -50.0
            }
        );
    }

    #[test]
    fn serde_shape_is_stable() {
        let json = serde_json::to_value(AudioSettings::default()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "input_device": null,
                "output_device": null,
                "processing": {
                    "echo_cancellation": true,
                    "noise_suppression": { "kind": "rn_noise" },
                    "auto_gain": true,
                    "auto_gain_max_db": 30.0,
                    "high_pass": true,
                    "cancel_system_audio": false,
                },
                "input_mode": { "kind": "voice_activity", "automatic": true, "threshold_db": -50.0 },
                "push_to_talk": { "key": null, "mouse_button": null, "gamepad_button": null },
                "input_gain_db": 0.0,
                "output_volume_percent": 100,
                "voice_bitrate_kbps": 64,
                "user_volumes": {},
                "user_share_volumes": {},
                "remote_cleaning": {
                    "enabled": false,
                    "attenuation_limit_db": 100.0,
                    "skip_cleaned": "neural",
                    "gpu": false,
                },
                "user_cleaning": {},
                "announce_cleaning": { "enabled": true, "cleaned_outside": false },
                "ringtone": true,
                "call_sounds": {
                    "enabled": true,
                    "others_joining": true,
                    "leaving": true,
                    "volume_percent": 60
                },
            })
        );
    }

    #[test]
    fn missing_fields_take_defaults() {
        let s: AudioSettings =
            serde_json::from_str(r#"{ "processing": { "auto_gain": false } }"#).unwrap();
        assert!(!s.processing.auto_gain);
        assert_eq!(s.processing.auto_gain_max_db, 30.0);
        assert!(s.processing.echo_cancellation);
        assert_eq!(s.voice_bitrate_kbps, 64);
        assert_eq!(s.remote_cleaning, RemoteCleaning::default());
        let s: AudioSettings = serde_json::from_str(
            r#"{ "remote_cleaning": { "enabled": true }, "user_cleaning": { "@a:x": "never" } }"#,
        )
        .unwrap();
        assert!(s.remote_cleaning.enabled);
        assert_eq!(s.remote_cleaning.attenuation_limit_db, 100.0);
        assert_eq!(s.user_cleaning(&UserId::from("@a:x")), VoiceCleaning::Never);
        assert_eq!(s.remote_cleaning.skip_cleaned, SkipCleaned::Neural);
        assert_eq!(s.announce_cleaning, CleaningAnnouncement::default());
        assert!(s.announce_cleaning.enabled, "announced unless turned off");
    }
}

//! Devices, I/O threads and the voice engine. Knows nothing about Matrix or
//! LiveKit; the core adapts between this crate and the call. Internally
//! everything is 48 kHz mono `f32` in 10 ms [`Frame`]s.

mod chain;
mod convert;
mod denormals;
mod devices;
mod dfn;
mod enhancer;
mod frame;
mod gate;
mod io;
#[cfg(feature = "onnxruntime")]
pub mod onnx;
mod paths;
mod pipeline;
#[cfg(target_os = "linux")]
mod pw;
mod resample;
mod voice;
#[cfg(target_os = "windows")]
mod wasapi;

pub use chain::{
    CaptureChain, CaptureResult, ChainSettings, ChainStats, LEVEL_FLOOR_DB, NoiseMode, NsLevel,
};
pub use denormals::flush_denormals_on_this_thread;
pub use devices::{DeviceInfo, DeviceList, DeviceWatcher, list_devices};
#[cfg(feature = "onnxruntime")]
pub use dfn::DeepFilterBank;
pub use dfn::{
    DeepFilter, DeepFilterBackend, DeepFilterModel, DeepFilterStatus, default_model_dir,
    default_stateful_model,
};
pub use enhancer::{BatchCleaner, Enhancer};
pub use frame::{FRAME_LEN, Frame, SAMPLE_RATE, SILENCE};
pub use gate::GateMode;
pub use io::{AudioIo, IoConfig, IoEvent, IoInfo, Realtime, StreamInfo, VirtualDevice};
pub use pipeline::{FrameProcessor, IoCounters, IoStats};
pub use voice::{
    CLEANING_SLOTS, CleaningFlag, Meters, OUTGOING_RING_LEN, Outgoing, SOURCE_RING_LEN,
    SourceCleaning, SourceId, SourceInput, VoiceControl, VoiceEngine, VoiceStats,
};

/// Messages are fixed text: the backends' own error text is not stable.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AudioError {
    #[error("no audio device found")]
    NoDevice,
    #[error("the audio device is not available")]
    DeviceNotFound,
    #[error("the audio device is busy")]
    DeviceBusy,
    /// For example the microphone permission on macOS.
    #[error("permission to use the audio device was denied")]
    PermissionDenied,
    #[error("the audio device's format is not supported")]
    UnsupportedFormat,
    #[error("audio devices could not be listed")]
    Enumerate,
    #[error("nothing to open")]
    NothingToOpen,
    #[error("audio resampling failed")]
    Resampler,
    #[error("the noise suppression model could not be loaded")]
    Model,
    #[error("the audio backend failed")]
    Backend,
    #[error("internal audio error")]
    Internal,
    /// Another thread was opening or closing a WebGPU session; the next frame
    /// tries again.
    #[error("the GPU was busy for this frame")]
    GpuBusy,
}

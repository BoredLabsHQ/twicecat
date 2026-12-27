//! DeepFilterNet3 noise suppression: our STFT and features around the three
//! pulsed networks, run one 10 ms frame at a time. With the `onnxruntime`
//! feature the networks can run on a GPU as one stateful graph; the CPU graphs
//! stay loaded and take over if the GPU fails or falls behind.

#[cfg(feature = "onnxruntime")]
mod bank;
mod config;
mod dsp;
mod filter;
#[cfg(feature = "onnxruntime")]
mod gpu;
mod model;
mod signal;
#[cfg(feature = "onnxruntime")]
mod stateful;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

#[cfg(feature = "onnxruntime")]
pub use bank::DeepFilterBank;
pub use filter::{DeepFilter, DeepFilterModel};

// Local SNR thresholds as upstream's `deep-filter` binary sets them. The
// library's own defaults (-10, 30, 20) apply the ERB gains alone to fairly
// clean speech, which measured much worse (SI-SDR 4.9 dB against 18.6 dB).
/// Below this local SNR (dB) a frame is noise only: its gains are zero.
pub(crate) const MIN_DB: f32 = -15.0;
/// Above this the frame is clean speech: nothing is applied.
pub(crate) const MAX_DB_ERB: f32 = 35.0;
/// Above this only the ERB gains are applied, not the deep filter.
pub(crate) const MAX_DB_DF: f32 = 35.0;

/// `TWICECAT_MODEL_DIR`, else the cache or the package's copy.
pub fn default_model_dir() -> Option<PathBuf> {
    crate::paths::from_env_or_cache("TWICECAT_MODEL_DIR", "models/deepfilternet3")
}

/// `TWICECAT_STATEFUL_MODEL`, else the cache or the package's copy.
pub fn default_stateful_model() -> Option<PathBuf> {
    crate::paths::from_env_or_cache(
        "TWICECAT_STATEFUL_MODEL",
        "models/deepfilternet3-stateful/deepfilternet3_stateful.onnx",
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeepFilterBackend {
    Cpu,
    Gpu,
    /// The GPU failed (a driver error, a lost device).
    CpuAfterGpuError,
    /// The GPU missed its deadline at warm-up, or in too many recent frames.
    CpuAfterGpuTooSlow,
}

/// Where a running [`DeepFilter`] (or [`DeepFilterBank`]) is, readable from
/// other threads.
#[derive(Clone, Debug)]
pub struct DeepFilterStatus(Arc<AtomicU8>);

impl DeepFilterStatus {
    pub(crate) fn new_internal(backend: DeepFilterBackend) -> Self {
        let status = Self(Arc::new(AtomicU8::new(0)));
        status.set_internal(backend);
        status
    }

    pub(crate) fn set_internal(&self, backend: DeepFilterBackend) {
        let code = match backend {
            DeepFilterBackend::Cpu => 0,
            DeepFilterBackend::Gpu => 1,
            DeepFilterBackend::CpuAfterGpuError => 2,
            DeepFilterBackend::CpuAfterGpuTooSlow => 3,
        };
        self.0.store(code, Ordering::Relaxed);
    }

    /// For tests that fake a bank; not part of the audio crate's API.
    #[cfg(feature = "test-fakes")]
    pub fn new(backend: DeepFilterBackend) -> Self {
        Self::new_internal(backend)
    }

    /// For tests that fake a bank; not part of the audio crate's API.
    #[cfg(feature = "test-fakes")]
    pub fn set(&self, backend: DeepFilterBackend) {
        self.set_internal(backend);
    }

    pub fn get(&self) -> DeepFilterBackend {
        match self.0.load(Ordering::Relaxed) {
            1 => DeepFilterBackend::Gpu,
            2 => DeepFilterBackend::CpuAfterGpuError,
            3 => DeepFilterBackend::CpuAfterGpuTooSlow,
            _ => DeepFilterBackend::Cpu,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_reads_back_what_was_set() {
        let status = DeepFilterStatus::new_internal(DeepFilterBackend::Gpu);
        let reader = status.clone();
        for backend in [
            DeepFilterBackend::Cpu,
            DeepFilterBackend::CpuAfterGpuError,
            DeepFilterBackend::CpuAfterGpuTooSlow,
            DeepFilterBackend::Gpu,
        ] {
            status.set_internal(backend);
            assert_eq!(reader.get(), backend);
        }
    }
}

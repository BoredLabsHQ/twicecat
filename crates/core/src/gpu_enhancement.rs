//! DeepFilterNet3 on the GPU (cargo feature `gpu-enhancement`): which backends
//! run here, and loading it for the microphone or, as a bank of rows, for the
//! voices of a call. Without the feature a `gpu` setting runs on the CPU.

use std::path::Path;
use std::sync::Mutex;

use twicecat_audio::{BatchCleaner, DeepFilter, DeepFilterBackend, DeepFilterStatus};

use crate::api::{EnhancerBackend, GpuBackend};

/// What the probe found, once per process. A GPU load that started also fills
/// it, so a probe never runs next to a running GPU filter.
static AVAILABLE: Mutex<Option<Vec<GpuBackend>>> = Mutex::new(None);

pub(crate) fn probed() -> Option<Vec<GpuBackend>> {
    AVAILABLE.lock().ok().and_then(|a| a.clone())
}

/// A cleaner for several voices, where it runs, and its status, which says why
/// once it gave up.
pub(crate) type Bank = (Box<dyn BatchCleaner>, GpuBackend, DeepFilterStatus);

pub(crate) fn running(backend: DeepFilterBackend, gpu: Option<GpuBackend>) -> EnhancerBackend {
    match (backend, gpu) {
        (DeepFilterBackend::Gpu, Some(backend)) => EnhancerBackend::Gpu { backend },
        (DeepFilterBackend::CpuAfterGpuError, _) => EnhancerBackend::CpuAfterGpuError,
        (DeepFilterBackend::CpuAfterGpuTooSlow, _) => EnhancerBackend::CpuAfterGpuTooSlow,
        _ => EnhancerBackend::Cpu,
    }
}

#[cfg(feature = "gpu-enhancement")]
mod imp {
    use std::path::PathBuf;

    use super::*;
    use twicecat_audio::onnx::{Accelerator, OnnxRuntime, default_runtime_dir};

    /// TensorRT first: it is several times cheaper than CUDA, and without its
    /// libraries it fails at once and CUDA runs. Its first use on a machine
    /// builds an engine for the GPU (about 20 s, cached after). Then DirectML,
    /// then WebGPU for the GPUs the others do not reach.
    const PREFER: [Accelerator; 5] = Accelerator::ALL;

    fn backend(accelerator: Accelerator) -> GpuBackend {
        match accelerator {
            Accelerator::Cuda => GpuBackend::Cuda,
            Accelerator::TensorRt => GpuBackend::TensorRt,
            Accelerator::WebGpu => GpuBackend::WebGpu,
            Accelerator::DirectMl => GpuBackend::DirectMl,
            Accelerator::CoreMl => GpuBackend::CoreMl,
        }
    }

    fn runtime() -> Option<OnnxRuntime> {
        OnnxRuntime::load(&default_runtime_dir()?).ok()
    }

    /// The error says what is missing.
    fn gpu_parts() -> Result<(OnnxRuntime, PathBuf), String> {
        let runtime = runtime()
            .ok_or("ONNX Runtime is not installed (scripts/fetch-onnxruntime.sh cuda13)")?;
        let model = twicecat_audio::default_stateful_model()
            .filter(|m| m.exists())
            .ok_or("the GPU model is not installed (scripts/export-deepfilternet.sh)")?;
        Ok((runtime, model))
    }

    fn remember(backends: &[GpuBackend]) {
        if let Ok(mut available) = AVAILABLE.lock() {
            let list = available.get_or_insert_with(Vec::new);
            for backend in backends {
                if !list.contains(backend) {
                    list.push(*backend);
                }
            }
        }
    }

    /// One load or probe at a time: a CUDA graph capture in one forbids CUDA
    /// calls in the other.
    static GPU_WORK: Mutex<()> = Mutex::new(());

    /// Blocking, about a second.
    pub(crate) fn probe(models: &Path) -> Vec<GpuBackend> {
        let _work = GPU_WORK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(found) = probed() {
            return found;
        }
        let found: Vec<GpuBackend> = match gpu_parts() {
            Ok((runtime, model)) => DeepFilter::gpu_backends(models, &model, &runtime, &PREFER)
                .into_iter()
                .map(backend)
                .collect(),
            Err(_) => Vec::new(),
        };
        if let Ok(mut available) = AVAILABLE.lock() {
            *available = Some(found.clone());
        }
        found
    }

    /// Loads on the first backend that starts (blocking). `Ok` with no backend:
    /// the CPU runs, since no GPU started or it was too slow; `Err(reason)`:
    /// the GPU parts are missing.
    pub(crate) fn load(
        models: &Path,
        attenuation_limit_db: f32,
    ) -> Result<(DeepFilter, Option<GpuBackend>), String> {
        let _work = GPU_WORK.lock().unwrap_or_else(|e| e.into_inner());
        let (runtime, model) = gpu_parts()?;
        let (filter, accelerator) =
            DeepFilter::load_gpu(models, &model, attenuation_limit_db, &runtime, &PREFER)
                .map_err(|e: twicecat_audio::AudioError| e.to_string())?;
        let gpu = accelerator.map(backend);
        if let Some(gpu) = gpu {
            remember(&[gpu]);
        }
        Ok((filter, gpu))
    }

    /// Loads a bank for `rows` voices on the first backend that starts and
    /// keeps up (blocking: seconds, more for TensorRT's first engine at this
    /// size). `Ok(None)`: no GPU started or it was too slow; `Err(reason)`: the
    /// GPU parts are missing.
    pub(crate) fn load_bank(
        models: &Path,
        rows: usize,
        attenuation_limit_db: f32,
    ) -> Result<Option<Bank>, String> {
        let _work = GPU_WORK.lock().unwrap_or_else(|e| e.into_inner());
        let (runtime, model) = gpu_parts()?;
        let bank = twicecat_audio::DeepFilterBank::load(
            models,
            &model,
            rows,
            attenuation_limit_db,
            &runtime,
            &PREFER,
        )
        .map_err(|e| e.to_string())?;
        Ok(bank.map(|bank| {
            let gpu = backend(bank.accelerator());
            remember(&[gpu]);
            let status = bank.status();
            (Box::new(bank) as Box<dyn BatchCleaner>, gpu, status)
        }))
    }
}

#[cfg(not(feature = "gpu-enhancement"))]
mod imp {
    use super::*;

    const NOT_BUILT: &str = "this build has no GPU support (cargo feature gpu-enhancement)";

    pub(crate) fn probe(_models: &Path) -> Vec<GpuBackend> {
        Vec::new()
    }

    pub(crate) fn load(
        _models: &Path,
        _attenuation_limit_db: f32,
    ) -> Result<(DeepFilter, Option<GpuBackend>), String> {
        Err(NOT_BUILT.into())
    }

    pub(crate) fn load_bank(
        _models: &Path,
        _rows: usize,
        _attenuation_limit_db: f32,
    ) -> Result<Option<Bank>, String> {
        Err(NOT_BUILT.into())
    }
}

pub(crate) use imp::{load, load_bank, probe};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_running_backend_maps_onto_the_api() {
        assert_eq!(
            running(DeepFilterBackend::Gpu, Some(GpuBackend::Cuda)),
            EnhancerBackend::Gpu {
                backend: GpuBackend::Cuda
            }
        );
        assert_eq!(running(DeepFilterBackend::Cpu, None), EnhancerBackend::Cpu);
        assert_eq!(
            running(
                DeepFilterBackend::CpuAfterGpuTooSlow,
                Some(GpuBackend::Cuda)
            ),
            EnhancerBackend::CpuAfterGpuTooSlow
        );
        assert_eq!(
            running(DeepFilterBackend::CpuAfterGpuError, Some(GpuBackend::Cuda)),
            EnhancerBackend::CpuAfterGpuError
        );
    }
}

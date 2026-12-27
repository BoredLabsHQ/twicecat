//! ONNX Runtime for the opt-in GPU speech enhancement (feature `onnxruntime`),
//! loaded at run time from where `scripts/fetch-onnxruntime.sh` puts it (on
//! Windows, `scripts/build-onnxruntime-directml.sh` builds the DirectML
//! flavour, which Microsoft no longer publishes).
//!
//! An accelerator can be compiled in and still fail at run time (missing CUDA
//! or cuDNN libraries, an unsupported operator), so sessions try the requested
//! ones in order, then the CPU, and report what runs.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ort::ep::{self, ExecutionProvider, ExecutionProviderDispatch};
use ort::session::Session;
use ort::value::Tensor;

use crate::AudioError;

mod nvidia;
mod stateful_loop;
mod webgpu;

pub use nvidia::{default_cuda_dir, default_tensorrt_dir};
pub use stateful_loop::{LoopSpec, OnnxLoop};
pub(crate) use webgpu::Exclusive as WebGpuExclusive;
pub use webgpu::{WEBGPU_EP_VERSION, default_webgpu_dir};

/// The release `scripts/fetch-onnxruntime.sh` pins.
pub const ONNXRUNTIME_VERSION: &str = "1.28.3";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Accelerator {
    /// Needs the CUDA and cuDNN libraries.
    Cuda,
    /// Needs TensorRT's libraries.
    TensorRt,
    /// Any GPU with Vulkan (Linux), Direct3D 12 (Windows) or Metal (macOS),
    /// through ONNX Runtime's WebGPU plugin provider.
    WebGpu,
    /// Any DirectX 12 GPU on Windows.
    DirectMl,
    /// Apple's Neural Engine and GPU.
    CoreMl,
}

impl Accelerator {
    /// Preferred first: the fastest for the least CPU, as measured. DirectML
    /// before WebGPU: on an RTX 5090 a frame took 0.30 ms (0.11 ms of CPU)
    /// against 0.93 ms (0.85 ms). One runtime has either CUDA or DirectML,
    /// never both.
    pub const ALL: [Self; 5] = [
        Self::TensorRt,
        Self::Cuda,
        Self::DirectMl,
        Self::WebGpu,
        Self::CoreMl,
    ];

    /// `None` for a plugin provider, which is appended by device instead
    /// (`open_session`).
    fn dispatch(
        self,
        config: &SessionConfig<'_>,
        stream: Option<ComputeStream>,
    ) -> Option<ExecutionProviderDispatch> {
        Some(match self {
            // The heuristic picks convolution algorithms at once; the default
            // exhaustive search benchmarks them on the first frame (seconds).
            Self::Cuda => {
                let mut cuda = ep::CUDA::default()
                    .with_conv_algorithm_search(ep::cuda::ConvAlgorithmSearch::Heuristic)
                    .with_cuda_graph(config.graph_capture);
                if let Some(stream) = stream {
                    // SAFETY: `ComputeStream::new`'s caller keeps the stream
                    // alive as long as the session.
                    cuda = unsafe { cuda.with_compute_stream(stream.0.cast()) };
                }
                cuda.build().error_on_failure()
            }
            // Building an engine takes seconds to minutes, so it is cached. The
            // cache file is named after the graph, not the fixed shapes, and an
            // engine built for one batch size fails with another
            // (`setInputShape`): the dimensions go in its name.
            Self::TensorRt => {
                let mut trt = ep::TensorRT::default().with_cuda_graph(config.graph_capture);
                if let Some(stream) = stream {
                    // SAFETY: as for CUDA above.
                    trt = unsafe { trt.with_compute_stream(stream.0.cast()) };
                }
                if let Some(dir) = nvidia::engine_cache_dir() {
                    let dir = dir.to_string_lossy();
                    let shapes: String = config
                        .dimensions
                        .iter()
                        .map(|(name, size)| format!("_{name}{size}"))
                        .collect();
                    trt = trt
                        .with_engine_cache(true)
                        .with_engine_cache_path(dir.as_ref())
                        .with_engine_cache_prefix(format!("TensorrtExecutionProvider{shapes}"))
                        .with_timing_cache(true)
                        .with_timing_cache_path(dir.as_ref());
                }
                trt.build().error_on_failure()
            }
            Self::WebGpu => return None,
            Self::DirectMl => ep::DirectML::default().build().error_on_failure(),
            Self::CoreMl => ep::CoreML::default().build().error_on_failure(),
        })
    }

    fn compiled_in(self) -> bool {
        let available = match self {
            Self::Cuda => ep::CUDA::is_available(),
            Self::TensorRt => ep::TensorRT::is_available(),
            Self::WebGpu => return webgpu::device_listed(),
            Self::DirectMl => ep::DirectML::is_available(),
            Self::CoreMl => ep::CoreML::is_available(),
        };
        available.unwrap_or(false)
    }
}

/// As in the cache directory's name.
fn platform() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-aarch64",
        ("macos", "aarch64") => "osx-arm64",
        ("windows", "x86_64") => "win-x64",
        ("windows", "aarch64") => "win-arm64",
        _ => return None,
    })
}

fn library_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "onnxruntime.dll",
        "macos" => "libonnxruntime.dylib",
        _ => "libonnxruntime.so",
    }
}

/// `TWICECAT_ONNXRUNTIME_DIR`, else the first build found: in the user cache,
/// then the package; in each, GPU (CUDA 13, then 12), DirectML, CPU.
pub fn default_runtime_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("TWICECAT_ONNXRUNTIME_DIR") {
        return Some(PathBuf::from(dir));
    }
    runtime_candidates(&crate::paths::roots(), platform()?)
        .into_iter()
        .find(|dir| dir.join(library_name()).exists())
}

fn runtime_candidates(roots: &[PathBuf], platform: &str) -> Vec<PathBuf> {
    roots
        .iter()
        .flat_map(|root| {
            let base = root.join("onnxruntime").join(ONNXRUNTIME_VERSION);
            ["-gpu_cuda13", "-gpu_cuda12", "-directml", ""]
                .map(|flavour| base.join(format!("{platform}{flavour}")).join("lib"))
        })
        .collect()
}

/// Loaded once per process.
pub struct OnnxRuntime {
    accelerators: Vec<Accelerator>,
}

static RUNTIME: OnceLock<Result<Vec<Accelerator>, String>> = OnceLock::new();

/// Kept for the life of the process: ort releases the environment with its last
/// handle.
static ENVIRONMENT: OnceLock<ort::environment::Environment> = OnceLock::new();

pub(crate) fn environment() -> Result<&'static ort::environment::Environment, String> {
    ENVIRONMENT
        .get()
        .ok_or_else(|| "ONNX Runtime is not loaded".to_owned())
}

impl OnnxRuntime {
    /// Only the first call loads; later calls get the same result whatever
    /// `dir` they pass.
    pub fn load(dir: &Path) -> Result<Self, AudioError> {
        let loaded = RUNTIME.get_or_init(|| {
            nvidia::preload(dir);
            let environment = ort::init_from(dir.join(library_name()))
                .map_err(|e| e.to_string())?
                .with_name("twicecat")
                .build()
                .map_err(|e| e.to_string())?;
            if ENVIRONMENT.set(environment).is_err() {
                tracing::debug!("ONNX Runtime environment was already set up");
            }
            // Registered only to see whether WebGPU finds a GPU; sessions
            // register it again (see `webgpu`).
            let _webgpu = WebGpuExclusive::take();
            webgpu::set_dir(default_webgpu_dir());
            webgpu::register();
            let accelerators = Accelerator::ALL
                .into_iter()
                .filter(|a| a.compiled_in())
                .collect();
            webgpu::unregister();
            Ok(accelerators)
        });
        match loaded {
            Ok(accelerators) => Ok(Self {
                accelerators: accelerators.clone(),
            }),
            Err(e) => {
                tracing::warn!("ONNX Runtime could not be loaded: {e}");
                Err(AudioError::Model)
            }
        }
    }

    /// Compiled into this runtime; each can still fail when a session starts.
    pub fn accelerators(&self) -> &[Accelerator] {
        &self.accelerators
    }

    /// Tries `prefer` in order, then the CPU (`None`).
    pub fn session(
        &self,
        model: &Path,
        prefer: &[Accelerator],
    ) -> Result<(OnnxSession, Option<Accelerator>), AudioError> {
        self.session_with(model, prefer, &SessionConfig::default())
    }

    pub fn session_with(
        &self,
        model: &Path,
        prefer: &[Accelerator],
        config: &SessionConfig<'_>,
    ) -> Result<(OnnxSession, Option<Accelerator>), AudioError> {
        let open = |accelerator| open_session(model, accelerator, config, None);
        for &accelerator in prefer {
            // WebGPU sessions only through `open_loop`, which keeps WebGPU
            // work on one thread and the plugin registered while they live.
            if !self.accelerators.contains(&accelerator) || accelerator == Accelerator::WebGpu {
                continue;
            }
            match open(Some(accelerator)) {
                Ok(session) => return Ok((OnnxSession { session }, Some(accelerator))),
                Err(e) => tracing::info!("{accelerator:?} unavailable, trying the next: {e}"),
            }
        }
        let session = open(None).map_err(|e| {
            tracing::warn!("ONNX model could not be opened: {e}");
            AudioError::Model
        })?;
        Ok((OnnxSession { session }, None))
    }
}

/// A `cudaStream_t` for a session's CUDA and TensorRT providers to run on.
#[derive(Clone, Copy)]
pub(crate) struct ComputeStream(*mut std::ffi::c_void);

impl ComputeStream {
    /// # Safety
    /// `stream` must be a CUDA stream that outlives every session opened
    /// with it.
    pub(crate) unsafe fn new(stream: *mut std::ffi::c_void) -> Self {
        Self(stream)
    }
}

/// On the CPU when `accelerator` is `None`; `stream` is for CUDA and TensorRT.
pub(crate) fn open_session(
    model: &Path,
    accelerator: Option<Accelerator>,
    config: &SessionConfig<'_>,
    stream: Option<ComputeStream>,
) -> Result<Session, String> {
    // One stream of 10 ms frames: the calling thread runs the graph. The
    // default pool keeps a thread per core spinning after each run, which
    // burned most of the process's CPU time.
    let text = |e: ort::Error<_>| e.to_string();
    let mut builder = Session::builder(environment()?).map_err(|e| e.to_string())?;
    builder = builder.with_intra_threads(1).map_err(text)?;
    builder = builder.with_inter_threads(1).map_err(text)?;
    builder = builder.with_intra_op_spinning(false).map_err(text)?;
    builder = builder.with_inter_op_spinning(false).map_err(text)?;
    // ONNX Runtime's profiler: a trace of every run and node, written to
    // `<prefix>_<date>.json` when the session ends.
    if let Some(prefix) = std::env::var_os("TWICECAT_ONNX_PROFILE") {
        builder = builder.with_profiling(prefix).map_err(text)?;
    }
    for (name, size) in config.dimensions {
        builder = builder
            .with_dimension_override(*name, *size)
            .map_err(|e| e.to_string())?;
    }
    if accelerator == Some(Accelerator::WebGpu) {
        builder = webgpu::add_to_session(builder, config.graph_capture)?;
    } else if let Some(accelerator) = accelerator {
        // TensorRT runs what it supports; CUDA takes any node it does not.
        let fallback = (accelerator == Accelerator::TensorRt).then(|| {
            Accelerator::Cuda.dispatch(
                &SessionConfig {
                    graph_capture: false,
                    ..config.clone()
                },
                stream,
            )
        });
        builder = builder
            .with_execution_providers(
                accelerator
                    .dispatch(config, stream)
                    .into_iter()
                    .chain(fallback.flatten())
                    .collect::<Vec<_>>(),
            )
            .map_err(|e| e.to_string())?;
    }
    builder.commit_from_file(model).map_err(|e| e.to_string())
}

#[derive(Clone, Debug, Default)]
pub struct SessionConfig<'a> {
    /// Free dimensions fixed by name (such as `("batch", 1)`), so the runtime
    /// folds shape computations away instead of running them on every call.
    pub dimensions: &'a [(&'a str, i64)],
    /// CUDA and WebGPU: capture the graph on the first calls and replay it
    /// after. Needs every input and output bound to device memory at fixed
    /// addresses ([`OnnxLoop`] does it).
    pub graph_capture: bool,
}

pub struct OnnxSession {
    session: Session,
}

/// A tensor's shape and values.
pub type TensorData = (Vec<usize>, Vec<f32>);

impl OnnxSession {
    pub fn input_names(&self) -> Vec<String> {
        self.session
            .inputs()
            .iter()
            .map(|i| i.name().to_owned())
            .collect()
    }

    /// `-1` for a dimension left free, such as a batch axis.
    pub fn input_shapes(&self) -> Vec<(String, Vec<i64>)> {
        self.session
            .inputs()
            .iter()
            .map(|i| {
                let shape = i.dtype().tensor_shape().map(|s| s.to_vec());
                (i.name().to_owned(), shape.unwrap_or_default())
            })
            .collect()
    }

    /// Inputs by name; outputs in the model's order.
    pub fn run(&mut self, inputs: Vec<(&str, TensorData)>) -> Result<Vec<TensorData>, AudioError> {
        let fail = |e: ort::Error| {
            tracing::warn!("ONNX inference failed: {e}");
            AudioError::Internal
        };
        let mut values = Vec::with_capacity(inputs.len());
        for (name, (shape, data)) in inputs {
            let tensor = Tensor::from_array((shape, data)).map_err(fail)?;
            values.push((name.to_owned(), tensor.into_dyn()));
        }
        let outputs = self.session.run(values).map_err(fail)?;
        let mut out = Vec::with_capacity(outputs.len());
        for (_, value) in outputs.iter() {
            let (shape, data) = value.try_extract_tensor::<f32>().map_err(fail)?;
            let shape = shape
                .iter()
                .map(|d| usize::try_from(*d).unwrap_or(0))
                .collect();
            out.push((shape, data.to_vec()));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetched_gpu_build_in_the_cache_comes_before_the_bundled_cpu_build() {
        let roots = [PathBuf::from("/cache"), PathBuf::from("/pkg")];
        let dirs = runtime_candidates(&roots, "linux-x64");
        let at = |dir: &str| PathBuf::from(dir);
        assert_eq!(
            dirs,
            [
                at("/cache/onnxruntime/1.28.3/linux-x64-gpu_cuda13/lib"),
                at("/cache/onnxruntime/1.28.3/linux-x64-gpu_cuda12/lib"),
                at("/cache/onnxruntime/1.28.3/linux-x64-directml/lib"),
                at("/cache/onnxruntime/1.28.3/linux-x64/lib"),
                at("/pkg/onnxruntime/1.28.3/linux-x64-gpu_cuda13/lib"),
                at("/pkg/onnxruntime/1.28.3/linux-x64-gpu_cuda12/lib"),
                at("/pkg/onnxruntime/1.28.3/linux-x64-directml/lib"),
                at("/pkg/onnxruntime/1.28.3/linux-x64/lib"),
            ]
        );
        assert_eq!(ONNXRUNTIME_VERSION, "1.28.3", "update the paths above");
    }
}

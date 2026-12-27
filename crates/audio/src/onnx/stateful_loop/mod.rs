//! Runs a stateful model frame after frame: one input vector in, one output
//! vector out, and a state vector whose output becomes the next call's input.
//! Several independent rows (the model's batch) can run in one call, each with
//! its own state.
//!
//! On CUDA and WebGPU the state stays on the GPU and each call replays one
//! captured graph: one launch instead of one per kernel. Elsewhere, or when
//! capture fails, the state goes through the host.
//!
//! CUDA: the provider, the copies and the replay share one stream of ours,
//! which orders them. With synchronous `cudaMemcpy` on the default stream,
//! copies could overlap TensorRT's replay on its own stream and corrupt the
//! output. Two graphs swapping two state buffers would save a device copy, but
//! replays of a session's second graph read wrong data with ONNX Runtime 1.28.
//!
//! ONNX Runtime captures in CUDA's global capture mode, which forbids other
//! threads' "potentially unsafe" CUDA calls meanwhile: opening a session made a
//! loop on the audio thread fail. A thread that runs a loop therefore switches
//! itself to the thread-local mode.
//!
//! WebGPU sessions share one device, and using it from two threads at once
//! crashed the process: opening and closing a session waits for a run to end,
//! and a run during either is skipped, never waiting ([`AudioError::GpuBusy`]).

mod cuda;
mod host;
mod webgpu;

use std::ops::Range;
use std::path::Path;

use ort::session::Session;

use self::cuda::CudaLoop;
use self::host::HostLoop;
use self::webgpu::WebGpuLoop;
use super::webgpu as device;
use super::{Accelerator, OnnxRuntime, SessionConfig};
use crate::AudioError;

/// Every tensor is `[rows, len]` but the constants (`[len]`).
#[derive(Clone, Debug)]
pub struct LoopSpec<'a> {
    /// Name, and length per row.
    pub input: (&'a str, usize),
    /// Name, and length per row.
    pub output: (&'a str, usize),
    /// Set once; they never change.
    pub constants: &'a [(&'a str, &'a [f32])],
    /// Input and output names (the length comes from the model).
    pub state: (&'a str, &'a str),
    /// Free dimensions to fix (such as `("batch", 1)`); the batch one must be
    /// `rows`.
    pub dimensions: &'a [(&'a str, i64)],
    /// The batch, at least 1.
    pub rows: usize,
}

pub struct OnnxLoop {
    backend: Backend,
    /// Of all rows.
    input_len: usize,
    output: Vec<f32>,
    rows: usize,
}

enum Backend {
    Host(HostLoop),
    /// On WebGPU without graph capture.
    HostWebGpu(OnWebGpu<HostLoop>),
    Cuda(Box<CudaLoop>),
    WebGpu(OnWebGpu<Box<WebGpuLoop>>),
}

impl OnnxRuntime {
    /// On the first of `prefer` that starts, else the CPU (`None`).
    /// `TWICECAT_ONNX_CUDA_GRAPHS=0` keeps the state on the host, on WebGPU too
    /// (a way around a driver problem, and for comparisons).
    pub fn open_loop(
        &self,
        model: &Path,
        prefer: &[Accelerator],
        spec: &LoopSpec<'_>,
    ) -> Result<(OnnxLoop, Option<Accelerator>), AudioError> {
        if spec.rows == 0 {
            return Err(AudioError::Internal);
        }
        let make = |backend| OnnxLoop {
            backend,
            input_len: spec.rows * spec.input.1,
            output: vec![0.0; spec.rows * spec.output.1],
            rows: spec.rows,
        };
        let graphs = std::env::var_os("TWICECAT_ONNX_CUDA_GRAPHS").is_none_or(|v| v != "0");
        for &accelerator in prefer {
            if !self.accelerators().contains(&accelerator) {
                continue;
            }
            let opened = if accelerator == Accelerator::WebGpu {
                open_on_webgpu(model, spec, graphs)
            } else {
                open_elsewhere(model, spec, accelerator, graphs)
            };
            match opened {
                Ok(backend) => return Ok((make(backend), Some(accelerator))),
                Err(e) => tracing::info!("{accelerator:?} unavailable, trying the next: {e}"),
            }
        }
        let host = HostLoop::open(model, None, spec).map_err(|e| {
            tracing::warn!("ONNX model could not be opened: {e}");
            AudioError::Model
        })?;
        Ok((make(Backend::Host(host)), None))
    }
}

/// With a captured CUDA graph when it can, else the host loop.
fn open_elsewhere(
    model: &Path,
    spec: &LoopSpec<'_>,
    accelerator: Accelerator,
    graphs: bool,
) -> Result<Backend, String> {
    if graphs && matches!(accelerator, Accelerator::Cuda | Accelerator::TensorRt) {
        match CudaLoop::open(model, spec, accelerator) {
            Ok(cuda) => return Ok(Backend::Cuda(Box::new(cuda))),
            Err(e) => {
                tracing::info!("{accelerator:?} with CUDA graphs unavailable ({e}); trying without")
            }
        }
    }
    HostLoop::open(model, Some(accelerator), spec).map(Backend::Host)
}

/// With graph capture when it can, else the host loop. The device is held
/// throughout, also while a failed loop is dropped.
fn open_on_webgpu(model: &Path, spec: &LoopSpec<'_>, graphs: bool) -> Result<Backend, String> {
    let exclusive = device::Exclusive::take();
    let lease = device::Lease::take(&exclusive).ok_or("its provider did not register")?;
    if graphs {
        match WebGpuLoop::open(model, spec) {
            Ok(webgpu) => return Ok(Backend::WebGpu(OnWebGpu::new(Box::new(webgpu), lease))),
            Err(e) => tracing::info!("WebGPU with graph capture unavailable ({e}); trying without"),
        }
    }
    let host = HostLoop::open(model, Some(Accelerator::WebGpu), spec)?;
    Ok(Backend::HostWebGpu(OnWebGpu::new(host, lease)))
}

impl OnnxLoop {
    /// Input and output hold every row's, one after the other. On
    /// [`AudioError::GpuBusy`] nothing ran and the state is unchanged.
    pub fn run(&mut self, input: &[f32]) -> Result<&[f32], AudioError> {
        if input.len() != self.input_len {
            return Err(AudioError::Internal);
        }
        let output = &mut self.output;
        let result = match &mut self.backend {
            Backend::Host(host) => Some(host.run(input, output)),
            Backend::HostWebGpu(host) => device::run(|| host.run(input, output)),
            Backend::Cuda(cuda) => Some(cuda.run(input, output)),
            Backend::WebGpu(webgpu) => device::run(|| webgpu.run(input, output)),
        };
        match result {
            None => Err(AudioError::GpuBusy),
            Some(Err(e)) => {
                tracing::warn!("ONNX inference failed: {e}");
                Err(AudioError::Internal)
            }
            Some(Ok(())) => Ok(&self.output),
        }
    }

    /// Back to the initial (zero) state, every row.
    pub fn reset(&mut self) -> Result<(), AudioError> {
        self.reset_rows(0..self.rows)
    }

    /// The other rows go on.
    pub fn reset_row(&mut self, row: usize) -> Result<(), AudioError> {
        if row >= self.rows {
            return Err(AudioError::Internal);
        }
        self.reset_rows(row..row + 1)
    }

    fn reset_rows(&mut self, rows: Range<usize>) -> Result<(), AudioError> {
        let result = match &mut self.backend {
            Backend::Host(host) => Some(host.reset(rows)),
            Backend::HostWebGpu(host) => Some(host.reset(rows)),
            Backend::Cuda(cuda) => Some(cuda.reset(rows)),
            Backend::WebGpu(webgpu) => device::run(|| webgpu.reset(rows)),
        };
        match result {
            None => Err(AudioError::GpuBusy),
            Some(Err(e)) => {
                tracing::warn!("ONNX state reset failed: {e}");
                Err(AudioError::Internal)
            }
            Some(Ok(())) => Ok(()),
        }
    }

    pub fn replays_a_graph(&self) -> bool {
        matches!(self.backend, Backend::Cuda(_) | Backend::WebGpu(_))
    }
}

/// The last dimension of the state's input.
fn state_len(session: &Session, spec: &LoopSpec<'_>) -> Result<usize, String> {
    let name = spec.state.0;
    let outlet = session
        .inputs()
        .iter()
        .find(|i| i.name() == name)
        .ok_or_else(|| format!("no input {name}"))?;
    outlet
        .dtype()
        .tensor_shape()
        .and_then(|shape| shape.last().copied())
        .and_then(|len| usize::try_from(len).ok())
        .ok_or_else(|| format!("{name} has no fixed length"))
}

fn session_config<'a>(spec: &LoopSpec<'a>, graph_capture: bool) -> SessionConfig<'a> {
    SessionConfig {
        dimensions: spec.dimensions,
        graph_capture,
    }
}

/// A loop on WebGPU and its lease on the plugin, dropped (the session, then the
/// lease) while holding [`device::Exclusive`].
struct OnWebGpu<T> {
    /// Both in an `Option` only to be dropped in that order.
    inner: Option<T>,
    lease: Option<device::Lease>,
}

impl<T> OnWebGpu<T> {
    fn new(inner: T, lease: device::Lease) -> Self {
        Self {
            inner: Some(inner),
            lease: Some(lease),
        }
    }
}

impl<T> std::ops::Deref for OnWebGpu<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.inner.as_ref().expect("present until dropped")
    }
}

impl<T> std::ops::DerefMut for OnWebGpu<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.inner.as_mut().expect("present until dropped")
    }
}

impl<T> Drop for OnWebGpu<T> {
    fn drop(&mut self) {
        let _exclusive = device::Exclusive::take();
        drop(self.inner.take());
        drop(self.lease.take());
    }
}

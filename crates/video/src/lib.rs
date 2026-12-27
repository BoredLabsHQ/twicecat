//! Video: frames, colour conversion (CPU and Vulkan compute), the quality
//! ladder, the GPU probe and capture. Encoding is LiveKit's. Knows nothing about
//! Matrix, LiveKit or the UI.
//!
//! Frames, window titles, device serials and encoded bytes are never logged.

#[cfg(target_os = "linux")]
pub mod audio_share;
pub mod capture;
pub mod convert;
mod frame;
pub mod gpu;
pub mod ladder;
pub mod probe;
#[cfg(target_os = "linux")]
mod pw_session;
pub mod test_pattern;

pub use frame::{ColorSpace, CpuFrame, Frame, Matrix, PixelFormat, Plane, Range};
#[cfg(target_os = "linux")]
pub use frame::{DmaBufFrame, DmaBufPlane};

/// Messages are fixed text.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VideoError {
    #[error("invalid frame: {0}")]
    InvalidFrame(&'static str),
    #[error("colour conversion failed")]
    Conversion,
    #[error("invalid bitstream: {0}")]
    InvalidBitstream(&'static str),
}

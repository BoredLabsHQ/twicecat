//! The internal audio format: the rate and frame size of WebRTC audio
//! processing and of Opus voice in LiveKit.

/// Hz.
pub const SAMPLE_RATE: u32 = 48_000;

/// Samples per 10 ms.
pub const FRAME_LEN: usize = (SAMPLE_RATE / 100) as usize;

/// Mono samples in -1.0..=1.0.
pub type Frame = [f32; FRAME_LEN];

pub const SILENCE: Frame = [0.0; FRAME_LEN];

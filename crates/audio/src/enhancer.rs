//! What can be plugged into the voice engine to clean speech. Both kinds are
//! loaded off the processing thread and handed back through
//! [`crate::VoiceControl`] to be dropped: freeing a model or a GPU context
//! would stall the audio.

use crate::AudioError;
use crate::frame::Frame;

/// Cleans one voice: the microphone ([`crate::NoiseMode::Enhancer`]) or a
/// remote one.
pub trait Enhancer: Send + 'static {
    /// In place. An error removes the enhancer: the chain falls back to
    /// RNNoise, a remote voice plays as it came.
    fn enhance(&mut self, frame: &mut Frame) -> Result<(), AudioError>;
    /// Most attenuation applied, dB (100 or more: no limit). Enhancers without
    /// one ignore it.
    fn set_attenuation_limit(&mut self, _db: f32) {}
}

/// Cleans several remote voices in one call per frame, each in a row of its
/// own.
pub trait BatchCleaner: Send + 'static {
    /// Starts `row` afresh, for a new voice.
    fn reset_row(&mut self, row: usize) -> Result<(), AudioError>;
    /// Cleans each of `frames` in place, as the row at the same place in
    /// `rows`. An error (a failing or too slow GPU) removes the bank: its
    /// voices play as they came.
    fn clean(&mut self, frames: &mut [Frame], rows: &[usize]) -> Result<(), AudioError>;
    /// Most attenuation applied, dB (100 or more: no limit).
    fn set_attenuation_limit(&mut self, _db: f32) {}
}

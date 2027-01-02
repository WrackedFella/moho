//! [`AudioOutput`] backed by Kira and the default audio device.

use crate::error::AudioResult;
use crate::output::{AudioOutput, Playback};
use kira::AudioManager;
use kira::backend::{Backend, DefaultBackend};
use kira::sound::FromFileError;
use kira::sound::static_sound::StaticSoundHandle;
use kira::sound::streaming::StreamingSoundHandle;

/// Plays voices on Kira's main track.
pub struct KiraOutput<B: Backend = DefaultBackend> {
    manager: AudioManager<B>,
}

/// One sound playing on a [`KiraOutput`].
pub enum KiraVoice {
    /// Decoded in full before it started.
    Decoded(StaticSoundHandle),
    /// Decoded on its own thread while it plays.
    Streamed(StreamingSoundHandle<FromFileError>),
}

impl KiraOutput {
    /// Opens the default audio device.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::InitializationFailed`](crate::AudioError::InitializationFailed)
    /// if no device can be opened.
    pub fn open_default() -> AudioResult<Self> {
        todo!("open Kira's default backend")
    }
}

impl<B: Backend> KiraOutput<B> {
    /// An output on a manager the test built, with its own backend and main-track effects.
    #[cfg(test)]
    pub(crate) fn with_manager(manager: AudioManager<B>) -> Self {
        Self { manager }
    }
}

impl<B: Backend> AudioOutput for KiraOutput<B> {
    type Voice = KiraVoice;

    fn start(&mut self, _playback: Playback) -> AudioResult<KiraVoice> {
        todo!("start a Kira sound")
    }

    fn set_volume(&mut self, _voice: &mut KiraVoice, _volume: f32) {
        todo!("set a Kira sound's volume")
    }

    fn stop(&mut self, _voice: KiraVoice) {
        todo!("stop a Kira sound")
    }

    fn detach(&mut self, _voice: KiraVoice) {
        todo!("detach a Kira sound")
    }
}

#[cfg(test)]
mod tests;

//! The calls a game makes on a long sound.

use super::AudioSystem;
use crate::audio_source::AudioSource;
use crate::blockage::Blockage;
use crate::error::AudioResult;
use crate::long_sound::{Layer, SoundId};
use crate::output::AudioOutput;
use crate::reach::Reach;

impl<O: AudioOutput> AudioSystem<O> {
    /// Layer 0 is the source's own file, at full level. `more_layers` follow from 1.
    ///
    /// # Errors
    ///
    /// [`AudioError::NoPlace`](crate::AudioError::NoPlace) when the source has no place in the
    /// world, and the errors of loading and starting each layer.
    pub fn start_long_sound(
        &mut self,
        _source: &AudioSource,
        _more_layers: &[Layer],
    ) -> AudioResult<SoundId> {
        todo!("start a long sound")
    }

    /// Moves the sound to `position`, in metres.
    pub fn move_sound(&mut self, _id: SoundId, _position: [f32; 3]) {
        todo!("move a long sound")
    }

    /// Sets the sound's own volume, as `AudioSource::with_volume` does.
    pub fn set_sound_volume(&mut self, _id: SoundId, _volume: f32) {
        todo!("set a long sound's volume")
    }

    /// Sets how far the sound carries.
    pub fn set_sound_reach(&mut self, _id: SoundId, _reach: Reach) {
        todo!("set a long sound's reach")
    }

    /// Sets how much stands between the sound and the listener.
    pub fn set_sound_blockage(&mut self, _id: SoundId, _blockage: Blockage) {
        todo!("set a long sound's blockage")
    }

    /// Sets the level of one layer; layer 0 is the source's own file.
    ///
    /// # Errors
    ///
    /// [`AudioError::NoSuchLayer`](crate::AudioError::NoSuchLayer) past the last layer.
    pub fn set_layer_volume(
        &mut self,
        _id: SoundId,
        _layer: usize,
        _volume: f32,
    ) -> AudioResult<()> {
        todo!("set a layer's volume")
    }

    /// Whether the sound has not ended. It must not decide anything in the simulation.
    pub fn is_playing(&self, _id: SoundId) -> bool {
        todo!("tell whether a long sound plays")
    }

    /// Fades the sound out and forgets it.
    pub fn stop_sound(&mut self, _id: SoundId) {
        todo!("stop a long sound")
    }
}

//! The calls a game makes on a long sound.

use super::AudioSystem;
use crate::audio_source::{AudioCategory, AudioSource};
use crate::blockage::Blockage;
use crate::error::{AudioError, AudioResult};
use crate::long_sound::{Layer, Placement, Playing, SoundId};
use crate::output::{AudioOutput, Heard, LongLayer, LongPlayback};
use crate::reach::Reach;
use crate::spatial::stereo_pan;
use glam::Vec3;
use tracing::warn;

impl<O: AudioOutput> AudioSystem<O> {
    /// Starts a sound that plays from its place for as long as the game wants. Layer 0 is the
    /// source's own file, at full level. `more_layers` follow from 1, start on the same sample
    /// and stay in step.
    ///
    /// The source's volume, reach, blockage, category and looping mean what they mean for
    /// [`play_audio_source`](Self::play_audio_source). Out of reach, muted or at volume 0 the
    /// sound starts unheard and its time runs; it is heard once it is in reach again. Every
    /// layer is decoded in full before the call returns.
    ///
    /// # Errors
    ///
    /// [`AudioError::NoPlace`] when the source has no position, or a category that is not
    /// placed (interface, music), and the errors of loading and starting each layer.
    pub fn start_long_sound(
        &mut self,
        source: &AudioSource,
        more_layers: &[Layer],
    ) -> AudioResult<SoundId> {
        let Some(position) = Self::world_position(source) else {
            return Err(AudioError::NoPlace(source.path().to_owned()));
        };
        let placement = Placement {
            position,
            volume: source.volume(),
            reach: source.reach(),
            blockage: source.blockage(),
            category: source.category().clone(),
        };
        let mut layers = vec![LongLayer {
            path: source.path().to_owned(),
            bytes: self.audio_cache.get_audio(source.path())?,
            volume: 1.0,
        }];
        for layer in more_layers {
            let path = layer.path();
            layers.push(LongLayer {
                bytes: self.audio_cache.get_audio(&path)?,
                path,
                volume: layer.volume(),
            });
        }
        let count = layers.len();
        let heard = self.heard_by(&placement);

        let voice = self.output.start_long(LongPlayback {
            layers,
            looped: source.looped(),
            heard,
        })?;

        let id = self.long.name();
        self.long.playing.insert(
            id,
            Playing {
                path: source.path().to_owned(),
                placement,
                layers: count,
                heard,
                voice,
            },
        );
        Ok(id)
    }

    /// Moves the sound to `position`, in metres. A sound that is over is left alone.
    pub fn move_sound(&mut self, id: SoundId, position: [f32; 3]) {
        self.change_long_sound(id, |placement| {
            placement.position = Vec3::from_array(position);
        });
    }

    /// Sets the sound's own volume, 0 to 1, as `AudioSource::with_volume` does. A sound that
    /// is over is left alone.
    pub fn set_sound_volume(&mut self, id: SoundId, volume: f32) {
        self.change_long_sound(id, |placement| {
            placement.volume = volume.clamp(0.0, 1.0);
        });
    }

    /// Sets how far the sound carries. A sound that is over is left alone.
    pub fn set_sound_reach(&mut self, id: SoundId, reach: Reach) {
        self.change_long_sound(id, |placement| placement.reach = Some(reach));
    }

    /// Sets how much stands between the sound and the listener. A sound that is over is left
    /// alone.
    pub fn set_sound_blockage(&mut self, id: SoundId, blockage: Blockage) {
        self.change_long_sound(id, |placement| placement.blockage = blockage);
    }

    /// Sets the level of one layer, 0 to 1; layer 0 is the source's own file. A sound that is
    /// over is left alone.
    ///
    /// # Errors
    ///
    /// [`AudioError::NoSuchLayer`] past the last layer.
    pub fn set_layer_volume(&mut self, id: SoundId, layer: usize, volume: f32) -> AudioResult<()> {
        if self.forget_if_over(id) {
            return Ok(());
        }
        let Some(playing) = self.long.playing.get_mut(&id) else {
            return Ok(());
        };
        if layer >= playing.layers {
            return Err(AudioError::NoSuchLayer(layer));
        }
        self.output
            .set_layer_volume(&mut playing.voice, layer, volume.clamp(0.0, 1.0));
        Ok(())
    }

    /// Whether the sound has not ended. A sound out of reach is still playing. It must not
    /// decide anything in the simulation: a spoken line can end between any two calls.
    pub fn is_playing(&self, id: SoundId) -> bool {
        self.long
            .playing
            .get(&id)
            .is_some_and(|playing| !self.output.has_ended(&playing.voice))
    }

    /// Fades the sound out and forgets it. A sound that is over is left alone.
    pub fn stop_sound(&mut self, id: SoundId) {
        if self.forget_if_over(id) {
            return;
        }
        if let Some(playing) = self.long.playing.remove(&id) {
            self.let_go(playing);
        }
    }

    /// Stops the long sounds of `category`, or all of them for `None`.
    pub(super) fn stop_long_sounds(&mut self, category: Option<&AudioCategory>) {
        let ids: Vec<SoundId> = self
            .long
            .playing
            .iter()
            .filter(|(_, playing)| {
                category.is_none_or(|wanted| *wanted == playing.placement.category)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.stop_sound(id);
        }
    }

    /// Works the level, side and cutoff out again for the sound `only`, or for every long
    /// sound, and lets go of those that are over.
    pub(super) fn relevel_long_sounds(&mut self, only: Option<SoundId>) {
        let ids: Vec<SoundId> = match only {
            Some(id) => vec![id],
            None => self.long.playing.keys().copied().collect(),
        };
        for id in ids {
            self.relevel_long_sound(id);
        }
    }

    fn relevel_long_sound(&mut self, id: SoundId) {
        if self.forget_if_over(id) {
            return;
        }
        let Some(playing) = self.long.playing.get(&id) else {
            return;
        };
        let heard = self.heard_by(&playing.placement);
        if heard == playing.heard {
            return;
        }
        let Some(playing) = self.long.playing.get_mut(&id) else {
            return;
        };
        match self.output.set_heard(&mut playing.voice, heard) {
            Ok(()) => playing.heard = heard,
            Err(error) => {
                // Trying again each frame would log each frame.
                warn!(path = %playing.path, %error, "A long sound could not be heard and is over");
                self.long.playing.remove(&id);
            }
        }
    }

    /// Applies `change` to the placement of a sound that is still playing and levels it again.
    fn change_long_sound(&mut self, id: SoundId, change: impl FnOnce(&mut Placement)) {
        if self.forget_if_over(id) {
            return;
        }
        if let Some(playing) = self.long.playing.get_mut(&id) {
            change(&mut playing.placement);
            self.relevel_long_sounds(Some(id));
        }
    }

    /// Lets go of the sound if its files have played to their end; true when it is gone.
    fn forget_if_over(&mut self, id: SoundId) -> bool {
        let over = self
            .long
            .playing
            .get(&id)
            .is_some_and(|playing| self.output.has_ended(&playing.voice));
        if over {
            self.long.playing.remove(&id);
        }
        over
    }

    /// Fades a sound out and releases it.
    fn let_go(&mut self, mut playing: Playing<O>) {
        if playing.heard.is_some()
            && let Err(error) = self.output.set_heard(&mut playing.voice, None)
        {
            warn!(path = %playing.path, %error, "A long sound could not be faded out");
        }
    }

    /// How the sound is heard from where the listener is; `None` out of reach or silent.
    fn heard_by(&self, placement: &Placement) -> Option<Heard> {
        let spatial = self.gain_at(placement.position, placement.reach)?;
        let volume =
            self.settings.effective_volume(&placement.category) * placement.volume * spatial;
        if volume > 0.0 {
            Some(Heard {
                volume,
                gain: stereo_pan(&self.listener, placement.position),
                low_pass_hz: placement.blockage.cutoff_hz(),
            })
        } else {
            None
        }
    }
}

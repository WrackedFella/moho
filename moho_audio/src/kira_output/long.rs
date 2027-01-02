//! Long sounds on Kira: one track for the whole sound, its layers, and the return.
//!
//! ```text
//! layer 0 --+
//! layer 1 --+--> constant 1e-20 --> mono --> low-pass --> panning --> volume --> world track
//! ```
//!
//! Place, wall and distance change once for the whole sound, so they are set on the track and
//! each layer keeps only its own volume. Kira's own placing is not used: its distance and side
//! rules differ from the engine's.
//!
//! Out of reach a sound is let go and only its time runs, counted by one Kira clock of the
//! output. It is heard again on a new track, started where the time has got to.

use super::{KiraOutput, NoiseFloor, ear_levels, play_error, to_decibels};
use crate::error::{AudioError, AudioResult};
use crate::output::{Heard, LongLayer, LongPlayback};
use kira::backend::Backend;
use kira::effect::Effect;
use kira::effect::filter::{FilterBuilder, FilterHandle};
use kira::effect::panning_control::{PanningControlBuilder, PanningControlHandle};
use kira::info::Info;
use kira::sound::PlaybackPosition;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::track::{TrackBuilder, TrackHandle};
use kira::{Frame, Tween};
use std::io::Cursor;
use std::time::Duration;

/// How long every change to a long sound takes: a few frames of the game, so turning the head
/// makes no steps.
const LONG_GLIDE: Duration = Duration::from_millis(50);
/// The low-pass when nothing is in the way, at the top of what the ear hears.
const OPEN_HZ: f32 = 20_000.0;
/// Ticks of the clock in a second; the clock also reports the part of a tick.
pub(super) const CLOCK_TICKS_PER_SECOND: f64 = 1_000.0;

fn glide() -> Tween {
    Tween {
        duration: LONG_GLIDE,
        ..Tween::default()
    }
}

/// A change that takes no time, for pausing and resuming a track.
fn at_once() -> Tween {
    Tween {
        duration: Duration::ZERO,
        ..Tween::default()
    }
}

/// Sets both ears to the mean of the two, so a two-channel file is placed as one sound.
struct Mono;

impl Effect for Mono {
    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info) {
        for frame in input {
            *frame = frame.as_mono();
        }
    }
}

/// One file of a long sound, decoded in full.
///
/// Kira 0.12.6 cannot return a stream to a place part-way through: the stream never finds its
/// last frames, goes silent at the end and its thread uses a whole core for ever. A stream also
/// wakes Kira's thread every millisecond, about five times the cost of a decoded sound. So a
/// long sound is decoded when it starts, at the price of about 21 MB a minute at 44.1 kHz.
struct DecodedLayer {
    data: StaticSoundData,
    volume: f32,
}

/// The track of a heard long sound, and the handles that change it.
struct HeardTrack {
    track: TrackHandle,
    filter: FilterHandle,
    panning: PanningControlHandle,
    /// One per layer; `None` for a layer that has already ended.
    sounds: Vec<Option<StaticSoundHandle>>,
}

impl Drop for HeardTrack {
    fn drop(&mut self) {
        // The track goes on until the layers have faded out, then Kira removes it.
        for sound in self.sounds.iter_mut().flatten() {
            sound.stop(glide());
        }
    }
}

/// One long sound playing on a [`KiraOutput`](super::KiraOutput).
pub struct KiraLongVoice {
    /// The first layer's path, named in errors.
    name: String,
    layers: Vec<DecodedLayer>,
    looped: bool,
    /// The clock's time in seconds when the sound started.
    started_at: f64,
    /// How long the longest layer is, in seconds.
    length: f64,
    /// `None` while the sound is out of reach.
    track: Option<HeardTrack>,
}

impl<B: Backend> KiraOutput<B> {
    /// The clock's time in seconds.
    fn clock_seconds(&self) -> f64 {
        let time = self.clock.time();
        (time.ticks as f64 + time.fraction) / CLOCK_TICKS_PER_SECOND
    }

    pub(super) fn start_long_voice(
        &mut self,
        playback: LongPlayback,
    ) -> AudioResult<KiraLongVoice> {
        let LongPlayback {
            layers,
            looped,
            heard,
        } = playback;
        let name = layers
            .first()
            .map(|layer| layer.path.clone())
            .unwrap_or_default();
        let layers = layers
            .into_iter()
            .map(decode)
            .collect::<AudioResult<Vec<_>>>()?;
        let length = layers
            .iter()
            .map(|layer| layer.data.num_frames() as f64 / f64::from(layer.data.sample_rate))
            .fold(0.0, f64::max);
        let mut voice = KiraLongVoice {
            name,
            layers,
            looped,
            started_at: self.clock_seconds(),
            length,
            track: None,
        };
        if let Some(heard) = heard {
            self.hear(&mut voice, heard, false)?;
        }
        Ok(voice)
    }

    pub(super) fn set_long_heard(
        &mut self,
        voice: &mut KiraLongVoice,
        heard: Option<Heard>,
    ) -> AudioResult<()> {
        match (heard, &mut voice.track) {
            // Dropping the track fades its layers out and frees it.
            (None, _) => voice.track = None,
            (Some(heard), None) => self.hear(voice, heard, true)?,
            (Some(heard), Some(track)) => {
                let (volume, panning) = ear_levels(heard.volume, heard.gain);
                track.track.set_volume(to_decibels(volume), glide());
                track.panning.set_panning(panning, glide());
                track
                    .filter
                    .set_cutoff(f64::from(heard.low_pass_hz.unwrap_or(OPEN_HZ)), glide());
            }
        }
        Ok(())
    }

    pub(super) fn set_long_layer_volume(
        &mut self,
        voice: &mut KiraLongVoice,
        layer: usize,
        volume: f32,
    ) {
        voice.layers[layer].volume = volume;
        if let Some(track) = &mut voice.track
            && let Some(sound) = &mut track.sounds[layer]
        {
            sound.set_volume(to_decibels(volume), glide());
        }
    }

    pub(super) fn long_has_ended(&self, voice: &KiraLongVoice) -> bool {
        !voice.looped && self.clock_seconds() - voice.started_at >= voice.length
    }

    /// Puts the sound on a new track, each layer at the place the time has got to, fading in
    /// when it returns.
    ///
    /// The fade in is each layer's own: fading through the track's `resume` does not work,
    /// since Kira skips a fade on a track paused and resumed in one block and it clicks.
    fn hear(&mut self, voice: &mut KiraLongVoice, heard: Heard, fade_in: bool) -> AudioResult<()> {
        let elapsed = (self.clock_seconds() - voice.started_at).max(0.0);
        let (volume, panning) = ear_levels(heard.volume, heard.gain);
        let mut builder = TrackBuilder::new()
            .persist_until_sounds_finish(true)
            .volume(to_decibels(volume));
        builder.add_built_effect(Box::new(NoiseFloor));
        builder.add_built_effect(Box::new(Mono));
        let filter = builder.add_effect(
            FilterBuilder::new().cutoff(f64::from(heard.low_pass_hz.unwrap_or(OPEN_HZ))),
        );
        let panning = builder.add_effect(PanningControlBuilder(panning.into()));
        let mut track = self
            .world
            .add_sub_track(builder)
            .map_err(|_| AudioError::PlaybackFailed(format!("{}: too many tracks", voice.name)))?;
        // Every layer is put on the paused track and the track resumed, so they all start on
        // the same sample and two layers that cancel each other stay silent.
        track.pause(at_once());
        let mut heard_track = HeardTrack {
            track,
            filter,
            panning,
            sounds: Vec::with_capacity(voice.layers.len()),
        };
        let played: AudioResult<()> = voice.layers.iter().try_for_each(|layer| {
            let sound = play_layer(&mut heard_track.track, layer, voice, elapsed, fade_in)?;
            heard_track.sounds.push(sound);
            Ok(())
        });
        heard_track.track.resume(at_once());
        played?;
        voice.track = Some(heard_track);
        Ok(())
    }
}

fn decode(layer: LongLayer) -> AudioResult<DecodedLayer> {
    let LongLayer {
        path,
        bytes,
        volume,
    } = layer;
    let data = StaticSoundData::from_cursor(Cursor::new(bytes))
        .map_err(|e| AudioError::LoadFailed(format!("Failed to decode {path}: {e}")))?;
    // Looped, a file without frames would hang Kira's sound thread.
    if data.num_frames() == 0 {
        return Err(AudioError::LoadFailed(format!("{path} holds no sound")));
    }
    Ok(DecodedLayer { data, volume })
}

/// Plays one layer from where `elapsed` seconds have brought it, fading in if `fade_in`;
/// `None` when an unlooped layer has already ended.
fn play_layer(
    track: &mut TrackHandle,
    layer: &DecodedLayer,
    voice: &KiraLongVoice,
    elapsed: f64,
    fade_in: bool,
) -> AudioResult<Option<StaticSoundHandle>> {
    let frames = layer.data.num_frames();
    let mut at = (elapsed * f64::from(layer.data.sample_rate)) as usize;
    let mut data = layer.data.clone();
    if voice.looped {
        at %= frames;
        data = data.loop_region(..);
    } else if at >= frames {
        return Ok(None);
    }
    let data = data
        .volume(to_decibels(layer.volume))
        .start_position(PlaybackPosition::Samples(at))
        .fade_in_tween(fade_in.then(glide));
    let playback_failed = |m: &str| AudioError::PlaybackFailed(format!("{}: {m}", voice.name));
    track.play(data).map(Some).map_err(|e| {
        play_error(e, playback_failed, |()| {
            playback_failed("the sound could not be built")
        })
    })
}

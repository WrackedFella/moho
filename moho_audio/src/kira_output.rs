//! [`AudioOutput`] backed by Kira and the default audio device.

use crate::error::{AudioError, AudioResult};
use crate::output::{AudioOutput, Playback};
use crate::reverb::Reverb;
use crate::spatial::StereoGain;
use kira::backend::{Backend, DefaultBackend};
use kira::effect::filter::FilterBuilder;
use kira::sound::FromFileError;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::sound::streaming::{StreamingSoundData, StreamingSoundHandle};
use kira::track::TrackBuilder;
use kira::{AudioManager, AudioManagerSettings, Decibels, Panning, PlaySoundError, Tween};
use std::io::Cursor;

/// Plays voices on Kira's main track; a blocked sound plays on a filtered sub-track of its
/// own that stays alive until the sound finishes.
pub struct KiraOutput<B: Backend = DefaultBackend> {
    manager: AudioManager<B>,
}

/// One sound playing on a [`KiraOutput`].
pub enum KiraVoice {
    /// Decoded in full before it started.
    Decoded(Decoded),
    /// Decoded on its own thread while it plays. Only unplaced sounds stream, so it has no
    /// ear gains to keep.
    Streamed(StreamingSoundHandle<FromFileError>),
}

/// A decoded sound's Kira handle and the factor its ear gains put into the volume.
pub struct Decoded {
    handle: StaticSoundHandle,
    /// 1.0 for an unplaced sound; a later volume is multiplied by it to keep the balance.
    ear_scale: f32,
}

impl KiraOutput {
    /// Opens the default audio device.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::InitializationFailed`] if no device can be opened.
    pub fn open_default() -> AudioResult<Self> {
        let manager = AudioManager::<DefaultBackend>::new(AudioManagerSettings::default())
            .map_err(|e| AudioError::InitializationFailed(e.to_string()))?;
        Ok(Self { manager })
    }
}

#[cfg(test)]
impl<B: Backend> KiraOutput<B> {
    /// An output on a manager the test built, with its own backend and main-track effects.
    pub(crate) fn with_manager(manager: AudioManager<B>) -> Self {
        Self { manager }
    }
}

impl<B: Backend> AudioOutput for KiraOutput<B> {
    type Voice = KiraVoice;

    fn start(&mut self, playback: Playback) -> AudioResult<KiraVoice> {
        let Playback {
            path,
            bytes,
            volume,
            looped,
            pan,
            low_pass_hz,
            echoes: _,
        } = playback;
        let load_failed =
            |e: FromFileError| AudioError::LoadFailed(format!("Failed to decode {path}: {e}"));
        let playback_failed = |e: &str| AudioError::PlaybackFailed(format!("{path}: {e}"));

        // Kira 0.12.6 cannot return a FLAC stream to its start, so a looping FLAC would stop
        // after one pass; it is decoded in full instead.
        // A streamed sound plays on the main track, which has no filter.
        let streamed = looped && pan.is_none() && !is_flac(&bytes) && low_pass_hz.is_none();
        let ear_scale = pan.map_or(1.0, ear_scale);
        let (volume, panning) = match pan {
            Some(gain) => ear_levels(volume, gain),
            None => (volume, Panning::CENTER),
        };
        let decibels = to_decibels(volume);

        if streamed {
            let data = StreamingSoundData::from_cursor(Cursor::new(bytes))
                .map_err(load_failed)?
                .loop_region(..)
                .volume(decibels)
                .panning(panning);
            self.manager
                .play(data)
                .map(KiraVoice::Streamed)
                .map_err(|e| play_error(e, playback_failed, load_failed))
        } else {
            let mut data = StaticSoundData::from_cursor(Cursor::new(bytes)).map_err(load_failed)?;
            if pan.is_some() {
                data.frames = data.frames.iter().map(|frame| frame.as_mono()).collect();
            }
            let data = if looped { data.loop_region(..) } else { data };
            let data = data.volume(decibels).panning(panning);
            let not_built = |()| playback_failed("the sound could not be built");
            let handle = match low_pass_hz {
                None => self.manager.play(data),
                Some(cutoff) => {
                    // A filter belongs to a track, and the track must outlive the game's
                    // handle so the sound plays to its end.
                    let mut track = self
                        .manager
                        .add_sub_track(
                            TrackBuilder::new()
                                .persist_until_sounds_finish(true)
                                .with_effect(FilterBuilder::new().cutoff(f64::from(cutoff))),
                        )
                        .map_err(|_| playback_failed("too many tracks"))?;
                    track.play(data)
                }
            }
            .map_err(|e| play_error(e, playback_failed, not_built))?;
            Ok(KiraVoice::Decoded(Decoded { handle, ear_scale }))
        }
    }

    fn set_volume(&mut self, voice: &mut KiraVoice, volume: f32) {
        match voice {
            KiraVoice::Decoded(decoded) => decoded
                .handle
                .set_volume(to_decibels(volume * decoded.ear_scale), Tween::default()),
            KiraVoice::Streamed(handle) => handle.set_volume(to_decibels(volume), Tween::default()),
        }
    }

    fn stop(&mut self, voice: KiraVoice) {
        match voice {
            KiraVoice::Decoded(mut decoded) => decoded.handle.stop(Tween::default()),
            KiraVoice::Streamed(mut handle) => handle.stop(Tween::default()),
        }
    }

    fn detach(&mut self, _voice: KiraVoice) {
        // Dropping a Kira handle lets its sound play to the end.
    }

    fn set_reverb(&mut self, _reverb: Option<Reverb>) {
        // Stub: the tracks and the reverb are not built yet.
    }
}

/// Kira's refusal to play a sound, as the error the seam reports.
fn play_error<E>(
    error: PlaySoundError<E>,
    playback_failed: impl Fn(&str) -> AudioError,
    build_failed: impl FnOnce(E) -> AudioError,
) -> AudioError {
    match error {
        PlaySoundError::SoundLimitReached => playback_failed("too many sounds"),
        PlaySoundError::IntoSoundError(e) => build_failed(e),
    }
}

fn is_flac(bytes: &[u8]) -> bool {
    bytes.starts_with(b"fLaC")
}

/// Volume in decibels, held at Kira's floor so a silent volume never reaches minus infinity,
/// and at full level for an infinite one so no fade is given a non-finite target.
fn to_decibels(volume: f32) -> Decibels {
    // Not "above zero" covers zero, negatives and NaN in one comparison.
    if volume.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return Decibels::SILENCE;
    }
    if volume.is_infinite() {
        return Decibels::IDENTITY;
    }
    Decibels((20.0 * volume.log10()).max(Decibels::SILENCE.0))
}

/// One volume and a panning that make Kira's `sqrt(1 -/+ p)` ear factors equal `gain`.
fn ear_levels(volume: f32, gain: StereoGain) -> (f32, Panning) {
    let left = gain.left * gain.left;
    let right = gain.right * gain.right;
    let total = left + right;
    if total <= 0.0 {
        return (0.0, Panning::CENTER);
    }
    (volume * ear_scale(gain), Panning((right - left) / total))
}

/// The factor `ear_levels` puts into a volume: `sqrt((l² + r²) / 2)`.
fn ear_scale(gain: StereoGain) -> f32 {
    ((gain.left * gain.left + gain.right * gain.right) / 2.0).sqrt()
}

#[cfg(test)]
mod tests;

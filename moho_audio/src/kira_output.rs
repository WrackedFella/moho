//! [`AudioOutput`] backed by Kira and the default audio device.

use crate::error::{AudioError, AudioResult};
use crate::output::{AudioOutput, Heard, LongPlayback, Playback};
use crate::reverb::Reverb;
use crate::spatial::StereoGain;
use kira::backend::{Backend, DefaultBackend};
use kira::clock::{ClockHandle, ClockSpeed};
use kira::effect::Effect;
use kira::effect::filter::FilterBuilder;
use kira::effect::reverb::{ReverbBuilder, ReverbHandle};
use kira::info::Info;
use kira::sound::FromFileError;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::sound::streaming::{StreamingSoundData, StreamingSoundHandle};
use kira::track::{SendTrackBuilder, SendTrackHandle, TrackBuilder, TrackHandle};
use kira::{
    AudioManager, AudioManagerSettings, Decibels, Easing, Frame, Mix, Panning, PlaySoundError,
    ResourceLimitReached, Tween,
};
use std::io::Cursor;
use std::time::Duration;

mod long;

use long::KiraLongVoice;

/// How long a change of place takes to settle; a starting value to tune by ear.
const GLIDE: Duration = Duration::from_millis(500);
/// Kira's feedback for a tail: the reverb's eight delay lines average 0.03068 s, and each trip
/// round them multiplies the echo by the feedback, so a tail of `t` seconds (60 dB) needs
/// `0.001^(0.03068 / t)`.
const MEAN_DELAY_SECONDS: f64 = 0.03068;
/// Kira's damping at full is a reverb that holds a faint constant for ever, so the game's 1
/// maps below it.
const DAMPING_SCALE: f64 = 0.9;
/// Added to the reverb's input so its dying tail never reaches subnormal numbers.
const NOISE_FLOOR: f32 = 1e-20;

/// Plays voices on Kira's main track, and the sounds that echo on a world track under it; a
/// blocked sound plays on a filtered sub-track of its own that stays alive until the sound
/// finishes.
///
/// ```text
/// main track  <- music, interface sounds
///   ^-- world track  <- sound effects, voices, blocked sounds' tracks
///   |       | sends a copy
///   ^-- room track   <- Kira's reverb, echo only; its volume is the level
/// ```
pub struct KiraOutput<B: Backend = DefaultBackend> {
    manager: AudioManager<B>,
    world: TrackHandle,
    room: Room,
    /// Counts the time a long sound has been rendered, heard or not.
    clock: ClockHandle,
}

/// The send track that holds the reverb, and the reverb's own handle.
struct Room {
    track: SendTrackHandle,
    reverb: ReverbHandle,
}

/// Adds a constant far below hearing to everything that passes.
///
/// Kira's reverb gets stuck in subnormal numbers (floats too small for the processor's fast
/// path) within a minute of the last sound, and its cost then rises from 0.2% of a core to
/// 10% and stays there. A constant ahead of it keeps its tail in normal numbers.
struct NoiseFloor;

impl Effect for NoiseFloor {
    fn process(&mut self, input: &mut [Frame], _dt: f64, _info: &Info) {
        for frame in input {
            frame.left += NOISE_FLOOR;
            frame.right += NOISE_FLOOR;
        }
    }
}

/// The world track and the room track under `manager`, the first sending a copy to the second.
///
/// The world track's own sub-tracks have the manager's whole capacity, since every blocked
/// sound plays under it.
fn add_tracks<B: Backend>(manager: &mut AudioManager<B>) -> AudioResult<(TrackHandle, Room)> {
    let mut room = SendTrackBuilder::new().volume(Decibels::SILENCE);
    room.add_built_effect(Box::new(NoiseFloor));
    let reverb = room.add_effect(
        ReverbBuilder::new()
            .mix(Mix::WET)
            .feedback(feedback(1.0))
            .damping(0.0),
    );
    let track = manager.add_send_track(room).map_err(track_failed("room"))?;
    let world = manager
        .add_sub_track(
            TrackBuilder::new()
                .sub_track_capacity(manager.sub_track_capacity())
                .with_send(&track, Decibels::IDENTITY),
        )
        .map_err(track_failed("world"))?;
    Ok((world, Room { track, reverb }))
}

fn track_failed(what: &'static str) -> impl FnOnce(ResourceLimitReached) -> AudioError {
    move |_| AudioError::InitializationFailed(format!("the {what} track could not be made"))
}

/// Kira's feedback for a tail of `tail_seconds`.
fn feedback(tail_seconds: f32) -> f64 {
    0.001f64.powf(MEAN_DELAY_SECONDS / f64::from(tail_seconds))
}

/// A glide whose start is gentle, so the echo is still heard shortly after it began to fade.
fn glide() -> Tween {
    Tween {
        duration: GLIDE,
        easing: Easing::InPowi(2),
        ..Tween::default()
    }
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
        Self::with_tracks(manager)
    }
}

impl<B: Backend> KiraOutput<B> {
    fn with_tracks(mut manager: AudioManager<B>) -> AudioResult<Self> {
        let (world, room) = add_tracks(&mut manager)?;
        let mut clock = manager
            .add_clock(ClockSpeed::TicksPerSecond(long::CLOCK_TICKS_PER_SECOND))
            .map_err(track_failed("clock"))?;
        clock.start();
        Ok(Self {
            manager,
            world,
            room,
            clock,
        })
    }
}

#[cfg(test)]
impl<B: Backend> KiraOutput<B> {
    /// An output on a manager the test built, with its own backend and main-track effects.
    pub(crate) fn with_manager(manager: AudioManager<B>) -> Self {
        Self::with_tracks(manager).expect("a test manager has room for the two tracks")
    }
}

impl<B: Backend> AudioOutput for KiraOutput<B> {
    type Voice = KiraVoice;
    type LongVoice = KiraLongVoice;

    fn start_long(&mut self, playback: LongPlayback) -> AudioResult<KiraLongVoice> {
        self.start_long_voice(playback)
    }

    fn set_heard(&mut self, voice: &mut KiraLongVoice, heard: Option<Heard>) -> AudioResult<()> {
        self.set_long_heard(voice, heard)
    }

    fn set_layer_volume(&mut self, voice: &mut KiraLongVoice, layer: usize, volume: f32) {
        self.set_long_layer_volume(voice, layer, volume);
    }

    fn has_ended(&self, voice: &KiraLongVoice) -> bool {
        self.long_has_ended(voice)
    }

    fn start(&mut self, playback: Playback) -> AudioResult<KiraVoice> {
        let Playback {
            path,
            bytes,
            volume,
            looped,
            pan,
            low_pass_hz,
            echoes,
        } = playback;
        let load_failed =
            |e: FromFileError| AudioError::LoadFailed(format!("Failed to decode {path}: {e}"));
        let playback_failed = |e: &str| AudioError::PlaybackFailed(format!("{path}: {e}"));

        // Kira 0.12.6 cannot return a FLAC stream to its start, so a looping FLAC would stop
        // after one pass; it is decoded in full instead.
        // A streamed sound plays on a track that has no filter.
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
            let played = if echoes {
                self.world.play(data)
            } else {
                self.manager.play(data)
            };
            played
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
                None if echoes => self.world.play(data),
                None => self.manager.play(data),
                Some(cutoff) => {
                    // A filter belongs to a track, and the track must outlive the game's
                    // handle so the sound plays to its end. It sits under the world track,
                    // so a blocked sound's echo is dull too.
                    let mut track = self
                        .world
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

    fn set_reverb(&mut self, reverb: Option<Reverb>) {
        let tween = glide();
        match reverb {
            Some(reverb) => {
                self.room
                    .reverb
                    .set_feedback(feedback(reverb.tail_seconds()), tween);
                self.room
                    .reverb
                    .set_damping(f64::from(reverb.damping()) * DAMPING_SCALE, tween);
                self.room
                    .track
                    .set_volume(to_decibels(reverb.level()), tween);
            }
            // Only the level glides, so a tail still sounding keeps its shape as it fades.
            None => self.room.track.set_volume(Decibels::SILENCE, tween),
        }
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

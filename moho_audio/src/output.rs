//! The seam between the audio rules and the thing that makes sound.

use crate::error::AudioResult;
use crate::reverb::Reverb;
use crate::spatial::StereoGain;

/// One sound to start: its encoded file bytes and how to play them.
#[derive(Debug, Clone)]
pub struct Playback {
    /// Where the bytes came from; named in decode errors.
    pub path: String,
    /// The encoded audio file.
    pub bytes: Vec<u8>,
    /// Final playback volume, already scaled by category and master settings.
    pub volume: f32,
    /// Whether the sound repeats until stopped.
    pub looped: bool,
    /// Per-ear gains for a positioned sound; `None` plays the file's own channels.
    pub pan: Option<StereoGain>,
    /// Tones above this many hertz are taken away; `None` leaves the sound unfiltered.
    pub low_pass_hz: Option<f32>,
    /// Whether the listener's place echoes this sound.
    pub echoes: bool,
}

/// How a long sound is heard from where the listener is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heard {
    /// Level of the whole sound, already scaled by category, master and distance.
    pub volume: f32,
    /// Per-ear gains of the whole sound.
    pub gain: StereoGain,
    /// Tones above this many hertz are taken away; `None` leaves the sound unfiltered.
    pub low_pass_hz: Option<f32>,
}

/// One file of a long sound.
#[derive(Debug, Clone)]
pub struct LongLayer {
    /// Where the bytes came from; named in decode errors.
    pub path: String,
    /// The encoded audio file.
    pub bytes: Vec<u8>,
    /// Level of this layer within the sound, 0 to 1.
    pub volume: f32,
}

/// One long sound to start: its layers, which all start on the same sample.
#[derive(Debug, Clone)]
pub struct LongPlayback {
    /// The files that play together; the sound ends with its longest.
    pub layers: Vec<LongLayer>,
    /// Whether every layer repeats until stopped.
    pub looped: bool,
    /// How it is heard at the start; `None` starts it unheard, with its time running.
    pub heard: Option<Heard>,
}

/// Plays sounds on behalf of [`AudioSystem`](crate::AudioSystem).
pub trait AudioOutput {
    /// Handle to one started sound.
    type Voice;

    /// Handle to one started long sound.
    type LongVoice;

    /// Starts a long sound.
    ///
    /// # Errors
    ///
    /// Returns an error if a layer cannot be decoded or holds no sound; nothing is started then.
    fn start_long(&mut self, playback: LongPlayback) -> AudioResult<Self::LongVoice>;

    /// Changes how a long sound is heard. `None` fades it out and frees what it holds, while
    /// its time goes on; stopping is `None` and then dropping the voice.
    ///
    /// # Errors
    ///
    /// Returns an error if the sound cannot be heard again.
    fn set_heard(&mut self, voice: &mut Self::LongVoice, heard: Option<Heard>) -> AudioResult<()>;

    /// Changes the level of one layer of a long sound.
    fn set_layer_volume(&mut self, voice: &mut Self::LongVoice, layer: usize, volume: f32);

    /// Whether every layer of an unlooped long sound has played to its end.
    fn has_ended(&self, voice: &Self::LongVoice) -> bool;

    /// Starts playing `playback`.
    ///
    /// # Errors
    ///
    /// Returns an error if the bytes cannot be decoded; nothing is started then.
    fn start(&mut self, playback: Playback) -> AudioResult<Self::Voice>;

    /// Changes the volume of a playing voice.
    fn set_volume(&mut self, voice: &mut Self::Voice, volume: f32);

    /// Stops a voice and releases it.
    fn stop(&mut self, voice: Self::Voice);

    /// Lets a voice play to its end without further control.
    fn detach(&mut self, voice: Self::Voice);

    /// Sets the place the listener is in; `None` is a place without an echo.
    fn set_reverb(&mut self, reverb: Option<Reverb>);
}

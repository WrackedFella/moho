//! Long sounds: the names and layers a game uses to keep a sound playing in the world, and
//! the map of the ones playing.

use crate::audio_source::AudioCategory;
use crate::blockage::Blockage;
use crate::output::{AudioOutput, Heard};
use crate::reach::Reach;
use glam::Vec3;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Names one long sound of one `AudioSystem`. Never reused.
///
/// It is presentation state: keep it beside the renderer's handles, never in simulation state
/// or a save. It counts within one `AudioSystem` and is no simulation id; a game maps its own
/// stable id to it, and starts its sounds again from its own state after a load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SoundId(pub(crate) u64);

/// A file that plays together with the sound's own.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    path: PathBuf,
    volume: f32,
}

impl Layer {
    /// `volume` is held to 0 to 1 and multiplies the sound's own.
    pub fn new<P: AsRef<Path>>(path: P, volume: f32) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            volume: held(volume),
        }
    }

    pub(crate) fn path(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    pub(crate) fn volume(&self) -> f32 {
        self.volume
    }
}

/// A volume held to 0 to 1; a volume that is not a number is silent.
pub(crate) fn held(volume: f32) -> f32 {
    if volume.is_nan() {
        0.0
    } else {
        volume.clamp(0.0, 1.0)
    }
}

/// Where a long sound is and how it is meant to be heard, before the listener's place is
/// taken into account.
pub(crate) struct Placement {
    pub position: Vec3,
    pub volume: f32,
    pub reach: Option<Reach>,
    pub blockage: Blockage,
    pub category: AudioCategory,
}

/// One long sound the output is playing.
pub(crate) struct Playing<O: AudioOutput> {
    pub path: String,
    pub placement: Placement,
    /// How many layers it has, the source's own file included.
    pub layers: usize,
    /// How it is heard now; `None` when it is out of reach or silent.
    pub heard: Option<Heard>,
    pub voice: O::LongVoice,
}

/// The long sounds of one `AudioSystem`, by id.
pub(crate) struct LongSounds<O: AudioOutput> {
    pub next: u64,
    pub playing: BTreeMap<SoundId, Playing<O>>,
}

impl<O: AudioOutput> LongSounds<O> {
    pub fn new() -> Self {
        Self {
            next: 0,
            playing: BTreeMap::new(),
        }
    }

    /// Names a new sound; a name is never given twice.
    pub fn name(&mut self) -> SoundId {
        let id = SoundId(self.next);
        self.next += 1;
        id
    }
}

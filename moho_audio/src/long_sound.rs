//! Long sounds: the names and layers a game uses to keep a sound playing in the world.

use std::path::{Path, PathBuf};

/// Names one long sound of one `AudioSystem`. Never reused.
///
/// It is presentation state: keep it beside the renderer's handles, never in simulation state
/// or a save.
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
            volume: volume.clamp(0.0, 1.0),
        }
    }
}

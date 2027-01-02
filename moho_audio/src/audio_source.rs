use crate::blockage::Blockage;
use crate::error::{AudioError, AudioResult};
use crate::reach::Reach;
use std::path::Path;

/// Represents an audio source/asset in the engine.
///
/// AudioSource handles metadata and provides a clean interface
/// for audio file management and caching.

#[derive(Debug, Clone)]
pub struct AudioSource {
    /// File path to the audio asset
    path: String,

    /// Volume multiplier for this source (0.0 to 1.0)
    volume: f32,

    /// Whether this sound should loop when played
    looped: bool,

    /// World position in metres; sound effects and voices fade with distance from the listener.
    position: Option<[f32; 3]>,

    /// Distance at which a positioned sound has faded to silence; none keeps the default fade.
    reach: Option<Reach>,

    /// How much stands between a positioned sound and the listener.
    blockage: Blockage,

    /// Category this audio source belongs to
    category: AudioCategory,
}

/// Audio categories for volume and control grouping
#[derive(Debug, Clone, PartialEq)]
pub enum AudioCategory {
    SoundEffect,
    Music,
    UserInterface,
    Voice,
}

impl AudioSource {
    /// Create a new audio source with default settings
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        Self {
            path: path.as_ref().to_string_lossy().to_string(),
            volume: 1.0,
            looped: false,
            position: None,
            reach: None,
            blockage: Blockage::NONE,
            category: AudioCategory::SoundEffect,
        }
    }

    // ── Accessors ───────────────────────────────────────────────────

    pub fn path(&self) -> &str {
        &self.path
    }
    pub fn volume(&self) -> f32 {
        self.volume
    }
    pub fn looped(&self) -> bool {
        self.looped
    }
    pub fn position(&self) -> Option<[f32; 3]> {
        self.position
    }
    pub fn category(&self) -> &AudioCategory {
        &self.category
    }

    /// Create a UI sound effect source
    pub fn ui_sound<P: AsRef<Path>>(path: P, volume: f32) -> Self {
        Self {
            path: path.as_ref().to_string_lossy().to_string(),
            volume,
            looped: false,
            position: None,
            reach: None,
            blockage: Blockage::NONE,
            category: AudioCategory::UserInterface,
        }
    }

    /// Create a background music source
    pub fn background_music<P: AsRef<Path>>(path: P, volume: f32) -> Self {
        Self {
            path: path.as_ref().to_string_lossy().to_string(),
            volume,
            looped: true,
            position: None,
            reach: None,
            blockage: Blockage::NONE,
            category: AudioCategory::Music,
        }
    }

    /// Set the volume for this audio source
    pub fn with_volume(mut self, volume: f32) -> Self {
        self.volume = volume.clamp(0.0, 1.0);
        self
    }

    /// Set whether this audio source should loop
    pub fn with_looping(mut self, looped: bool) -> Self {
        self.looped = looped;
        self
    }

    /// Set the world position; see the field for how it affects playback.
    pub fn with_position(mut self, position: [f32; 3]) -> Self {
        self.position = Some(position);
        self
    }

    /// Set how far the sound carries. Without a position it has no effect.
    pub fn with_reach(mut self, reach: Reach) -> Self {
        self.reach = Some(reach);
        self
    }

    pub fn reach(&self) -> Option<Reach> {
        self.reach
    }

    /// The sound loses its high tones, not its reach. Without a position it has no effect.
    pub fn with_blockage(mut self, blockage: Blockage) -> Self {
        self.blockage = blockage;
        self
    }

    /// How much stands between the sound and the listener.
    pub fn blockage(&self) -> Blockage {
        self.blockage
    }

    /// Set the audio category
    pub fn with_category(mut self, category: AudioCategory) -> Self {
        self.category = category;
        self
    }

    /// Validate that the audio file exists and is readable
    pub fn validate(&self) -> AudioResult<()> {
        if !Path::new(&self.path).exists() {
            return Err(AudioError::FileNotFound(self.path.clone()));
        }

        // Check if file extension is supported
        let path = Path::new(&self.path);
        if let Some(extension) = path.extension() {
            match extension.to_str() {
                Some("wav" | "ogg" | "mp3" | "flac") => Ok(()),
                Some(ext) => Err(AudioError::UnsupportedFormat(ext.to_string())),
                None => Err(AudioError::UnsupportedFormat("unknown".to_string())),
            }
        } else {
            Err(AudioError::UnsupportedFormat("no extension".to_string()))
        }
    }
}

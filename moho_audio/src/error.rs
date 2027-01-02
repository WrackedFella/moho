use thiserror::Error;

/// Result type for audio operations
pub type AudioResult<T> = Result<T, AudioError>;

/// Errors that can occur during audio operations
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum AudioError {
    #[error("Failed to initialize audio system: {0}")]
    InitializationFailed(String),

    #[error("Audio file not found: {0}")]
    FileNotFound(String),

    #[error("Unsupported audio format: {0}")]
    UnsupportedFormat(String),

    #[error("Failed to load audio file: {0}")]
    LoadFailed(String),

    #[error("Audio playback failed: {0}")]
    PlaybackFailed(String),

    #[error("Audio device error: {0}")]
    DeviceError(String),

    #[error("A reach must be finite and above zero metres, got {0}")]
    InvalidReach(f32),

    #[error("A blockage must be between 0 and 1, got {0}")]
    InvalidBlockage(f32),

    #[error("The reverb setting {setting} is out of range, got {value}")]
    InvalidReverb { setting: &'static str, value: f32 },

    #[error("Audio source {0} has no place in the world, so it cannot play as a long sound")]
    NoPlace(String),

    #[error("A long sound has no layer {0}")]
    NoSuchLayer(usize),

    #[error("IO error: {0}")]
    IoError(#[from] std::io::Error),
}

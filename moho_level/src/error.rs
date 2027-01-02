//! Level load errors.

use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::LevelHash;

/// A level failed to load; always names the level file.
#[derive(Debug)]
pub struct LevelError {
    path: PathBuf,
    kind: LevelErrorKind,
}

impl LevelError {
    pub(crate) fn new(path: &Path, kind: LevelErrorKind) -> Self {
        Self {
            path: path.to_path_buf(),
            kind,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn kind(&self) -> &LevelErrorKind {
        &self.kind
    }
}

impl fmt::Display for LevelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.kind)
    }
}

impl Error for LevelError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.kind.source()
    }
}

/// Why a level failed to load.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LevelErrorKind {
    #[error("cannot read file")]
    Read(#[source] std::io::Error),
    /// The parser's error is boxed so no `gltf` type is part of this crate's API.
    #[error("not a glTF file")]
    NotGltf(#[source] Box<dyn Error + Send + Sync>),
    #[error("buffer file `{uri}` cannot be read")]
    MissingBuffer {
        uri: String,
        #[source]
        source: std::io::Error,
    },
    #[error("buffer uri `{uri}` is not a relative file path")]
    UnsupportedBufferUri { uri: String },
    #[error("image file `{uri}` cannot be read")]
    MissingImage {
        uri: String,
        #[source]
        source: std::io::Error,
    },
    /// `image` is the URI, `#<index>` for an embedded image, or the file name for
    /// [`crate::load_image`].
    #[error("image `{image}`: {reason}")]
    BadImage { image: String, reason: String },
    /// `material` is the glTF material's name, or `#<index>` when it has none.
    #[error("paint of material `{material}`: {reason}")]
    BadPaint { material: String, reason: String },
    #[error("mesh {mesh}: {reason}")]
    BadMesh { mesh: usize, reason: String },
    #[error("skin {skin}: {reason}")]
    BadSkin { skin: usize, reason: String },
    #[error("animation {animation}: {reason}")]
    BadAnimation { animation: usize, reason: String },
    /// A model's `<base>_lodN` nodes do not form one valid detail group.
    #[error("detail levels of `{base}`: {reason}")]
    DetailLevels { base: String, reason: String },
    #[error("the level's mesh ids would pass the last world mesh id")]
    IdRangeOverflow,
    #[error("content hash is {found}, the recorded step expects {expected}")]
    HashMismatch {
        expected: LevelHash,
        found: LevelHash,
    },
    /// The scatter bake beside the level is unreadable or of an unknown version.
    #[error("scatter bake: {reason}")]
    ScatterBake { reason: String },
    /// The model loaded but lacks bones a humanoid needs; see [`crate::humanoid`].
    #[error(transparent)]
    NotHumanoid(#[from] crate::humanoid::MissingBones),
}

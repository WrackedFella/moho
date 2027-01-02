//! Surface-look contract: what a named surface looks like, as plain data.

use crate::texture::Rgba8Image;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// A repeating texture and how many metres of ground one repeat covers.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SurfaceTexture {
    pub image: Arc<Rgba8Image>,
    pub metres: f32,
}

impl SurfaceTexture {
    pub fn new(image: Arc<Rgba8Image>, metres: f32) -> Self {
        Self { image, metres }
    }
}

/// What one surface name looks like: a linear RGB colour that multiplies the texture.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SurfaceLook {
    pub colour: [f32; 3],
    pub texture: Option<SurfaceTexture>,
}

impl SurfaceLook {
    pub fn new(colour: [f32; 3]) -> Self {
        Self {
            colour,
            texture: None,
        }
    }
}

/// Why a set of looks was refused.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SurfaceLookError {
    /// A colour channel is not finite or is negative.
    BadColour { name: String },
    /// A texture's metres are not finite and above zero.
    BadMetres { name: String, metres: f32 },
    /// A texture is not a square whose side is a power of two.
    BadTextureSize { name: String, size: [u32; 2] },
    /// Two textures differ in size.
    MixedTextureSizes {
        name: String,
        side: u32,
        other: String,
        other_side: u32,
    },
    /// More looks than a texture array has layers.
    TooManyLooks { count: usize },
}

impl fmt::Display for SurfaceLookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadColour { name } => write!(f, "look {name:?} has a bad colour"),
            Self::BadMetres { name, metres } => {
                write!(f, "look {name:?} covers {metres} metres")
            }
            Self::BadTextureSize { name, size } => write!(
                f,
                "look {name:?} has a {}x{} texture, not a power-of-two square",
                size[0], size[1]
            ),
            Self::MixedTextureSizes {
                name,
                side,
                other,
                other_side,
            } => write!(
                f,
                "look {name:?} has a {side} pixel texture but {other:?} has {other_side}"
            ),
            Self::TooManyLooks { count } => write!(
                f,
                "{count} looks exceed the {} a set holds",
                SurfaceLooks::MAX_LOOKS
            ),
        }
    }
}

impl std::error::Error for SurfaceLookError {}

/// A validated set of looks, each found by surface name.
#[derive(Clone, Debug, Default)]
pub struct SurfaceLooks {
    /// Sorted by name.
    looks: Vec<(String, SurfaceLook)>,
}

impl SurfaceLooks {
    /// The most looks a set holds: wgpu's default texture array layers.
    pub const MAX_LOOKS: usize = 256;

    /// Validate `looks` into a set; a bad one refuses the whole set.
    pub fn new(looks: BTreeMap<String, SurfaceLook>) -> Result<Self, SurfaceLookError> {
        let _ = looks;
        todo!("SurfaceLooks::new")
    }

    /// The index of the look named `name`, in name order.
    pub fn index_of(&self, name: &str) -> Option<u32> {
        let _ = name;
        todo!("SurfaceLooks::index_of")
    }

    /// The looks in name order.
    pub fn iter(&self) -> impl Iterator<Item = &SurfaceLook> {
        self.looks.iter().map(|(_, look)| look)
    }
}

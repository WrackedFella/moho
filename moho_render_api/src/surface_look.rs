//! Surface-look contract: what a named surface of a level is made of.

use crate::Rgba8Image;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// What one surface looks like.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SurfaceLook {
    /// Linear RGB; a texture is multiplied by it.
    pub colour: [f32; 3],
    pub texture: Option<SurfaceTexture>,
}

impl SurfaceLook {
    /// A plain look of one linear RGB colour.
    pub fn new(colour: [f32; 3]) -> Self {
        Self {
            colour,
            texture: None,
        }
    }
}

/// A repeating picture laid over a surface from world position.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SurfaceTexture {
    pub image: Arc<Rgba8Image>,
    /// The side in metres of the square `image` covers before it repeats.
    pub metres: f32,
}

impl SurfaceTexture {
    pub fn new(image: Arc<Rgba8Image>, metres: f32) -> Self {
        Self { image, metres }
    }
}

/// Why a [`SurfaceLooks`] was refused; `name` is the surface at fault.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SurfaceLookError {
    /// A colour component is negative or not finite.
    BadColour { name: String },
    /// A texture's size in metres is not a positive finite number.
    BadMetres { name: String, metres: f32 },
    /// A texture is not a square whose side is a power of two.
    BadTextureSize { name: String, size: [u32; 2] },
    /// A texture's side differs from that of `other`, an earlier look of the set.
    MixedTextureSizes {
        name: String,
        side: u32,
        other: String,
        other_side: u32,
    },
    /// More than [`SurfaceLooks::MAX_LOOKS`] looks.
    TooManyLooks { count: usize },
}

impl fmt::Display for SurfaceLookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadColour { name } => write!(
                f,
                "the look of `{name}` has a colour component that is negative or not finite"
            ),
            Self::BadMetres { name, metres } => write!(
                f,
                "the texture of `{name}` covers {metres} m; it must be more than 0"
            ),
            Self::BadTextureSize { name, size } => write!(
                f,
                "the texture of `{name}` is {}x{}; it must be square with a power-of-two side",
                size[0], size[1]
            ),
            Self::MixedTextureSizes {
                name,
                side,
                other,
                other_side,
            } => write!(
                f,
                "the texture of `{name}` is {side} pixels a side and that of `{other}` is \
                 {other_side}; every look's texture must have one size"
            ),
            Self::TooManyLooks { count } => write!(
                f,
                "{count} looks exceed the limit of {}",
                SurfaceLooks::MAX_LOOKS
            ),
        }
    }
}

impl std::error::Error for SurfaceLookError {}

/// The looks of a game's surfaces by name. Every texture in the set has the same pixel size.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceLooks {
    /// In name order, which [`index_of`](Self::index_of) searches.
    looks: Vec<(String, SurfaceLook)>,
}

impl SurfaceLooks {
    /// The most looks a set holds: wgpu's default `max_texture_array_layers`.
    pub const MAX_LOOKS: usize = 256;

    /// Check `looks` and make them a set.
    ///
    /// # Errors
    ///
    /// The first fault in name order; see [`SurfaceLookError`].
    pub fn new(looks: BTreeMap<String, SurfaceLook>) -> Result<Self, SurfaceLookError> {
        if looks.len() > Self::MAX_LOOKS {
            return Err(SurfaceLookError::TooManyLooks { count: looks.len() });
        }
        let mut first: Option<(&String, u32)> = None;
        for (name, look) in &looks {
            if !look.colour.iter().all(|c| c.is_finite() && *c >= 0.0) {
                return Err(SurfaceLookError::BadColour { name: name.clone() });
            }
            let Some(texture) = &look.texture else {
                continue;
            };
            if !(texture.metres.is_finite() && texture.metres > 0.0) {
                return Err(SurfaceLookError::BadMetres {
                    name: name.clone(),
                    metres: texture.metres,
                });
            }
            let size = texture.image.size();
            let side = size[0];
            if size[1] != side || !side.is_power_of_two() {
                return Err(SurfaceLookError::BadTextureSize {
                    name: name.clone(),
                    size,
                });
            }
            let (other, other_side) = *first.get_or_insert((name, side));
            if side != other_side {
                return Err(SurfaceLookError::MixedTextureSizes {
                    name: name.clone(),
                    side,
                    other: other.clone(),
                    other_side,
                });
            }
        }
        Ok(Self {
            looks: looks.into_iter().collect(),
        })
    }

    /// The position of `name`'s look in [`iter`](Self::iter); `None` when it has none.
    pub fn index_of(&self, name: &str) -> Option<u32> {
        let index = self
            .looks
            .binary_search_by(|(other, _)| other.as_str().cmp(name))
            .ok()?;
        u32::try_from(index).ok()
    }

    /// The looks in name order.
    pub fn iter(&self) -> impl Iterator<Item = &SurfaceLook> {
        self.looks.iter().map(|(_, look)| look)
    }
}

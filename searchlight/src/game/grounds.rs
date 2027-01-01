//! What a level's ground materials look like, by the name the level file gives them.

use moho_render_api::{MaterialGpu, MaterialKey, RenderMaterial};

/// A ground a level can be made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LevelGround {
    Grass,
    Dirt,
    Stone,
    Reeds,
    Rock,
}

/// Material keys of the grounds count up from here, clear of the greybox paints'.
const GROUND_VARIANT_BASE: u8 = 0x40;

impl LevelGround {
    /// The ground a level's material `name` means; `None` for a name that is no ground.
    pub(super) fn of(name: &str) -> Option<Self> {
        match name {
            "grass" => Some(Self::Grass),
            "dirt" => Some(Self::Dirt),
            "stone" => Some(Self::Stone),
            "reeds" => Some(Self::Reeds),
            "rock" => Some(Self::Rock),
            _ => None,
        }
    }

    /// The linear colour of a flat surface.
    fn colour(self) -> [f32; 3] {
        match self {
            Self::Grass => [0.14, 0.24, 0.06],
            Self::Dirt => [0.20, 0.11, 0.055],
            Self::Stone => [0.33, 0.31, 0.26],
            Self::Reeds => [0.34, 0.26, 0.07],
            Self::Rock => [0.09, 0.10, 0.13],
        }
    }

    /// What a surface steeper than about 26 degrees keeps of the flat colour; grass and reeds
    /// thin out there.
    fn steep_tint(self) -> [f32; 3] {
        match self {
            Self::Grass | Self::Reeds => [0.95, 0.75, 0.7],
            Self::Dirt | Self::Stone | Self::Rock => [0.85, 0.85, 0.85],
        }
    }
}

impl RenderMaterial for LevelGround {
    fn to_gpu(&self) -> MaterialGpu {
        // World meshes draw as terrain: `albedo` colours flat surfaces, `params.xyz` steep ones.
        let ([r, g, b], tint) = (self.colour(), self.steep_tint());
        MaterialGpu {
            albedo: [r, g, b, 0.0],
            params: [r * tint[0], g * tint[1], b * tint[2], 0.0],
        }
    }

    fn dedup_key(&self) -> MaterialKey {
        MaterialKey {
            variant: GROUND_VARIANT_BASE + *self as u8,
            albedo_bits: [0; 3],
            fuzz_bits: 0,
            ref_idx_bits: 0,
            extra_bits: [0; 3],
        }
    }
}

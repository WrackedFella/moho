//! Planar reflections: the scene drawn again from a camera mirrored in a reflective plane.

pub(crate) mod math;
pub(crate) mod select;
pub(crate) mod surface;

/// How much detail the mirrors draw with.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum MirrorQuality {
    /// No reflection pass; a mirror shows the sky reflection only.
    Off,
    /// Reflection textures at half the surface size in each dimension.
    Half,
    /// Reflection textures at the surface size.
    Full,
}

impl MirrorQuality {
    /// The quality a `set_mirror_quality` level names: 0 Off, 1 Half, 2 Full, others Full.
    pub(crate) fn from_level(level: u8) -> Self {
        match level {
            0 => Self::Off,
            1 => Self::Half,
            _ => Self::Full,
        }
    }

    /// The reflection texture size for a surface of `surface` pixels; `None` when Off.
    /// Half rounds down and never gives a zero dimension.
    pub(crate) fn slot_size(self, surface: (u32, u32)) -> Option<(u32, u32)> {
        let (width, height) = surface;
        match self {
            Self::Off => None,
            Self::Half => Some(((width / 2).max(1), (height / 2).max(1))),
            Self::Full => Some((width, height)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_quality_halves_the_slot_size() {
        let surface = (1920, 1080);

        let full = MirrorQuality::Full.slot_size(surface);
        let half = MirrorQuality::Half.slot_size(surface);
        let tiny = MirrorQuality::Half.slot_size((1, 1));

        assert_eq!(full, Some((1920, 1080)));
        assert_eq!(half, Some((960, 540)));
        assert_eq!(tiny, Some((1, 1)), "a slot is never zero-sized");
        assert_eq!(
            MirrorQuality::Off.slot_size(surface),
            None,
            "Off allocates no slot"
        );
    }

    #[test]
    fn levels_map_0_off_1_half_2_full_and_others_full() {
        assert_eq!(MirrorQuality::from_level(0), MirrorQuality::Off);
        assert_eq!(MirrorQuality::from_level(1), MirrorQuality::Half);
        assert_eq!(MirrorQuality::from_level(2), MirrorQuality::Full);
        assert_eq!(MirrorQuality::from_level(3), MirrorQuality::Full);
        assert_eq!(MirrorQuality::from_level(u8::MAX), MirrorQuality::Full);
    }
}

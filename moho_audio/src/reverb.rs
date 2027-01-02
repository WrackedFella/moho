//! How one kind of place echoes, such as a hall or a tunnel.

use crate::error::{AudioError, AudioResult};

/// How one kind of place echoes, such as a hall or a tunnel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reverb {
    tail_seconds: f32,
    damping: f32,
    level: f32,
}

impl Reverb {
    /// The longest tail a place may have.
    pub const MAX_TAIL_SECONDS: f32 = 20.0;

    /// The time a tail takes to die out (to fall by 60 dB). Above 0, up to the maximum.
    /// Damping starts at 0.3 and level at 0.5.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::InvalidReverb`](crate::AudioError::InvalidReverb) when the tail
    /// is out of range, NaN included.
    pub fn new(tail_seconds: f32) -> AudioResult<Self> {
        // Written as "above zero" so NaN is refused with the rest.
        if !(tail_seconds > 0.0 && tail_seconds <= Self::MAX_TAIL_SECONDS) {
            return Err(AudioError::InvalidReverb {
                setting: "tail_seconds",
                value: tail_seconds,
            });
        }
        Ok(Self {
            tail_seconds,
            damping: 0.3,
            level: 0.5,
        })
    }

    /// How much sooner high tones die out than low ones: 0 is bare concrete, 1 a room full
    /// of soft furnishings.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::InvalidReverb`](crate::AudioError::InvalidReverb) unless
    /// `damping` is between 0 and 1.
    pub fn with_damping(self, damping: f32) -> AudioResult<Self> {
        check_fraction("damping", damping)?;
        Ok(Self { damping, ..self })
    }

    /// How loud the echo is, 0 to 1.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::InvalidReverb`](crate::AudioError::InvalidReverb) unless
    /// `level` is between 0 and 1.
    pub fn with_level(self, level: f32) -> AudioResult<Self> {
        check_fraction("level", level)?;
        Ok(Self { level, ..self })
    }

    /// The time the tail takes to fall by 60 dB.
    pub fn tail_seconds(&self) -> f32 {
        self.tail_seconds
    }

    /// How much sooner high tones die out than low ones.
    pub fn damping(&self) -> f32 {
        self.damping
    }

    /// How loud the echo is.
    pub fn level(&self) -> f32 {
        self.level
    }
}

fn check_fraction(setting: &'static str, value: f32) -> AudioResult<()> {
    if (0.0..=1.0).contains(&value) {
        Ok(())
    } else {
        Err(AudioError::InvalidReverb { setting, value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AudioError;

    #[track_caller]
    fn assert_refused(result: AudioResult<Reverb>, setting: &str, value: f32) {
        match result {
            Err(AudioError::InvalidReverb {
                setting: named,
                value: named_value,
            }) => {
                assert_eq!(named, setting, "{value}");
                assert_eq!(named_value.to_bits(), value.to_bits(), "{setting}");
            }
            other => panic!("{setting} of {value} should be refused, got {other:?}"),
        }
    }

    fn room() -> Reverb {
        Reverb::new(0.7).expect("a tail in range")
    }

    #[test]
    fn the_edges_of_each_range_are_accepted_and_just_past_them_refused() {
        let longest = Reverb::new(Reverb::MAX_TAIL_SECONDS).expect("the longest tail");
        let shortest = Reverb::new(f32::MIN_POSITIVE).expect("the shortest tail");

        assert_eq!(longest.tail_seconds(), Reverb::MAX_TAIL_SECONDS);
        assert_eq!(shortest.tail_seconds(), f32::MIN_POSITIVE);
        assert_refused(
            Reverb::new(Reverb::MAX_TAIL_SECONDS + 1e-5),
            "tail_seconds",
            Reverb::MAX_TAIL_SECONDS + 1e-5,
        );
        for (edge, expected) in [(0.0, 0.0), (1.0, 1.0)] {
            assert_eq!(
                room().with_damping(edge).expect("in range").damping(),
                expected
            );
            assert_eq!(room().with_level(edge).expect("in range").level(), expected);
        }
    }

    #[test]
    fn a_setting_outside_its_range_is_refused() {
        let bad_tails = [
            0.0,
            -0.0,
            -1.0,
            f32::MIN,
            Reverb::MAX_TAIL_SECONDS.next_up(),
            21.0,
            f32::MAX,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        let bad_fractions = [
            -f32::MIN_POSITIVE,
            -0.1,
            f32::MIN,
            1.0f32.next_up(),
            1.1,
            f32::MAX,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];

        for tail in bad_tails {
            assert_refused(Reverb::new(tail), "tail_seconds", tail);
        }
        for damping in bad_fractions {
            assert_refused(room().with_damping(damping), "damping", damping);
        }
        for level in bad_fractions {
            assert_refused(room().with_level(level), "level", level);
        }
        assert!(Reverb::new(Reverb::MAX_TAIL_SECONDS).is_ok());
        assert!(Reverb::new(f32::MIN_POSITIVE).is_ok());
        for end in [0.0, 1.0] {
            assert!(room().with_damping(end).is_ok(), "damping {end}");
            assert!(room().with_level(end).is_ok(), "level {end}");
        }
    }
}

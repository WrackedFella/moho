//! How much stands between a placed sound and the listener, and the cutoff that gives.

use crate::error::{AudioError, AudioResult};

/// The cutoff with nothing in the way, at the top of what the ear hears.
const OPEN_HZ: f32 = 20_000.0;
/// The cutoff when fully blocked; a starting value for playtesting.
const FULLY_BLOCKED_HZ: f32 = 800.0;

/// How blocked a placed sound is, from nothing in the way (0) to fully blocked (1).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Blockage(f32);

impl Blockage {
    /// Nothing in the way: the sound plays as it is.
    pub const NONE: Self = Self(0.0);
    /// Fully blocked: the sound loses most of its high tones.
    pub const FULL: Self = Self(1.0);

    /// Errors with [`AudioError::InvalidBlockage`] unless `amount` is between 0 and 1.
    pub fn new(amount: f32) -> AudioResult<Self> {
        if (0.0..=1.0).contains(&amount) {
            Ok(Self(amount))
        } else {
            Err(AudioError::InvalidBlockage(amount))
        }
    }

    /// Tones above this are taken away; `None` with nothing in the way.
    ///
    /// Equal steps of blockage are equal steps in pitch.
    pub(crate) fn cutoff_hz(self) -> Option<f32> {
        if self.0 == 0.0 {
            return None;
        }
        Some(OPEN_HZ * (FULLY_BLOCKED_HZ / OPEN_HZ).powf(self.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn blockage(amount: f32) -> Blockage {
        Blockage::new(amount).expect("an amount between 0 and 1")
    }

    /// A missing cutoff lets every tone through, which is the highest cutoff of all.
    fn openness(blockage: Blockage) -> f32 {
        blockage.cutoff_hz().unwrap_or(f32::INFINITY)
    }

    proptest! {
        #[test]
        fn more_blockage_gives_a_lower_cutoff(
            less in 0.0f32..=0.9,
            extra in 0.05f32..=0.1,
        ) {
            let more = less + extra;

            let less_open = openness(blockage(less));
            let more_open = openness(blockage(more));

            prop_assert!(
                more_open < less_open,
                "{more} gives {more_open} Hz, not under {less}'s {less_open} Hz"
            );
            prop_assert!(
                blockage(more).cutoff_hz().is_some_and(f32::is_finite),
                "{more} is blocked, so it has a cutoff"
            );
        }
    }

    #[test]
    fn an_amount_outside_the_range_is_refused() {
        let refused = [
            -f32::MIN_POSITIVE,
            -0.1,
            -1.0,
            f32::MIN,
            1.0f32.next_up(),
            1.1,
            2.0,
            f32::MAX,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];

        for amount in refused {
            let result = Blockage::new(amount);

            match result {
                Err(AudioError::InvalidBlockage(named)) => {
                    assert_eq!(
                        named.to_bits(),
                        amount.to_bits(),
                        "{amount} was named {named}"
                    );
                }
                other => panic!("an amount of {amount} should be refused, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_two_ends_and_the_middle_are_accepted() {
        for amount in [0.0, 0.5, 1.0] {
            let result = Blockage::new(amount);

            assert!(result.is_ok(), "{amount}: {result:?}");
        }
    }

    #[test]
    fn cutoff_is_800_hz_fully_blocked_and_4_khz_half_blocked() {
        let none = Blockage::NONE.cutoff_hz();
        let half = blockage(0.5).cutoff_hz();
        let full = Blockage::FULL.cutoff_hz();

        assert_eq!(none, None);
        let half = half.expect("half blocked has a cutoff");
        assert!((half - 4_000.0).abs() < 0.5, "half blocked: {half} Hz");
        let full = full.expect("fully blocked has a cutoff");
        assert!((full - 800.0).abs() < 0.5, "fully blocked: {full} Hz");
    }

    #[test]
    fn an_unset_blockage_is_nothing_in_the_way() {
        assert_eq!(Blockage::default(), Blockage::NONE);
        assert_eq!(Blockage::new(0.0).unwrap(), Blockage::NONE);
        assert_eq!(Blockage::new(1.0).unwrap(), Blockage::FULL);
    }

    #[test]
    fn with_blockage_applied_twice_keeps_the_last_blockage() {
        let source = crate::AudioSource::new("sounds/boom.wav");

        let blocked = source
            .clone()
            .with_blockage(Blockage::FULL)
            .with_blockage(blockage(0.25));

        assert_eq!(source.blockage(), Blockage::NONE);
        assert_eq!(blocked.blockage(), blockage(0.25));
    }
}

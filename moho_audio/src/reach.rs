//! How far a placed sound carries: a reach in metres and the fade up to it.

use crate::error::{AudioError, AudioResult};
use crate::spatial::REFERENCE_DISTANCE;

/// How fast the fade falls: the larger it is, the steeper the drop just past `near`. One place
/// to change how quickly sounds fade.
const FADE_STEEPNESS: f32 = 9.0;

/// The distance in metres at which a placed sound has faded to silence.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Reach(f32);

impl Reach {
    /// Errors with [`AudioError::InvalidReach`] unless `metres` is finite and above zero.
    pub fn new(metres: f32) -> AudioResult<Self> {
        if metres.is_finite() && metres > 0.0 {
            Ok(Self(metres))
        } else {
            Err(AudioError::InvalidReach(metres))
        }
    }

    pub fn metres(self) -> f32 {
        self.0
    }

    /// Volume multiplier `distance` metres from the sound; `None` from the reach on, or for a
    /// non-finite distance.
    ///
    /// Full volume up to `near` (the reference distance, or half the reach if that is nearer),
    /// then `(1 - t) / (1 + 9t)` with `t` the way from `near` to the reach, so it reaches zero
    /// exactly at the reach.
    pub fn gain(self, distance: f32) -> Option<f32> {
        if !distance.is_finite() || distance >= self.0 {
            return None;
        }
        let near = REFERENCE_DISTANCE.min(self.0 / 2.0);
        if distance <= near {
            return Some(1.0);
        }
        let t = (distance - near) / (self.0 - near);
        Some((1.0 - t) / (1.0 + FADE_STEEPNESS * t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn reach(metres: f32) -> Reach {
        Reach::new(metres).expect("a finite reach above zero")
    }

    #[test]
    fn a_reach_that_makes_no_sense_is_refused() {
        let refused = [
            0.0,
            -0.0,
            -1.0,
            -300.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];

        for metres in refused {
            let result = Reach::new(metres);

            match result {
                Err(AudioError::InvalidReach(named)) => {
                    assert_eq!(
                        named.to_bits(),
                        metres.to_bits(),
                        "{metres} was named {named}"
                    );
                }
                other => panic!("a reach of {metres} should be refused, got {other:?}"),
            }
        }
    }

    #[test]
    fn gain_is_full_near_the_sound_and_follows_the_fade() {
        // (reach, distance, gain), worked by hand from near = min(2, reach / 2),
        // t = (distance - near) / (reach - near), gain = (1 - t) / (1 + 9t).
        let rows = [
            (8.0, 0.0, 1.0),
            (8.0, 2.0, 1.0),
            (8.0, 3.0, 1.0 / 3.0),
            (8.0, 4.0, 1.0 / 6.0),
            (8.0, 6.0, 1.0 / 21.0),
            (30.0, 15.0, 15.0 / 145.0),
            (300.0, 150.0, 150.0 / 1630.0),
            (300.0, 250.0, 50.0 / 2530.0),
            (4.0, 2.0, 1.0),
            (4.0, 3.0, 1.0 / 11.0),
            (3.0, 0.0, 1.0),
            (3.0, 1.5, 1.0),
            (3.0, 2.25, 1.0 / 11.0),
            (0.5, 0.25, 1.0),
            (0.5, 0.375, 1.0 / 11.0),
        ];

        for (metres, distance, expected) in rows {
            let gain = reach(metres).gain(distance);

            let gain = gain.unwrap_or_else(|| panic!("reach {metres} at {distance} m was silent"));
            assert!(
                (gain - expected).abs() < 1e-5,
                "reach {metres} at {distance} m: {gain} != {expected}"
            );
        }
    }

    #[test]
    fn nothing_is_heard_at_the_reach_or_at_a_non_finite_distance() {
        let rows = [
            (8.0, 8.0),
            (8.0, 8.5),
            (300.0, 300.0),
            (3.0, 3.0),
            (0.5, 0.5),
            (8.0, f32::NAN),
            (8.0, f32::INFINITY),
            (8.0, f32::NEG_INFINITY),
        ];

        for (metres, distance) in rows {
            let gain = reach(metres).gain(distance);

            assert_eq!(gain, None, "reach {metres} at {distance} m");
        }
    }

    #[test]
    fn a_sound_just_inside_the_reach_is_still_heard() {
        let gain = reach(8.0).gain(7.99);

        assert!(gain.is_some_and(|gain| gain > 0.0), "{gain:?}");
    }

    proptest! {
        #[test]
        fn gain_just_inside_the_reach_is_under_a_hundredth(metres in 0.1f32..1000.0) {
            let gain = reach(metres).gain(metres * 0.99);

            let gain = gain.unwrap_or(0.0);
            prop_assert!(gain < 0.01, "reach {metres}: gain {gain} at 99%");
        }

        #[test]
        fn gain_at_half_the_reach_is_at_least_a_twentieth(metres in 0.1f32..1000.0) {
            let gain = reach(metres).gain(metres * 0.5);

            prop_assert!(
                gain.is_some_and(|gain| gain >= 0.05),
                "reach {metres}: gain {gain:?} at half"
            );
        }

        #[test]
        fn gain_never_rises_with_distance(
            metres in 0.1f32..1000.0,
            a in 0.0f32..1200.0,
            b in 0.0f32..1200.0,
        ) {
            let (near, far) = if a <= b { (a, b) } else { (b, a) };
            let sound = reach(metres);

            let near_gain = sound.gain(near);
            let far_gain = sound.gain(far);

            for gain in [near_gain, far_gain].into_iter().flatten() {
                prop_assert!(gain > 0.0 && gain <= 1.0, "reach {metres}: gain {gain}");
            }
            match (near_gain, far_gain) {
                (Some(n), Some(f)) => prop_assert!(
                    f <= n,
                    "reach {metres}: {far} m gain {f} > {near} m gain {n}"
                ),
                (None, Some(f)) => prop_assert!(
                    false,
                    "reach {metres}: {near} m silent but {far} m plays at {f}"
                ),
                _ => {}
            }
        }

        #[test]
        fn a_longer_reach_is_never_quieter(
            a in 0.1f32..1000.0,
            b in 0.1f32..1000.0,
            distance in 0.0f32..1200.0,
        ) {
            let (short, long) = if a <= b { (a, b) } else { (b, a) };

            let short_gain = reach(short).gain(distance).unwrap_or(0.0);
            let long_gain = reach(long).gain(distance).unwrap_or(0.0);

            prop_assert!(
                long_gain + 1e-6 >= short_gain,
                "at {distance} m reach {long} gives {long_gain}, reach {short} gives {short_gain}"
            );
        }
    }

    #[test]
    fn the_extreme_reaches_are_accepted_and_keep_the_gain_in_range() {
        let extremes = [f32::MAX, f32::MIN_POSITIVE, 1e-45];

        for metres in extremes {
            let sound = Reach::new(metres)
                .unwrap_or_else(|error| panic!("reach {metres:e} was refused: {error}"));

            let at_the_sound = sound.gain(0.0);
            let last_inside = sound.gain(metres.next_down());

            assert_eq!(at_the_sound, Some(1.0), "reach {metres:e} at 0 m");
            let gain =
                last_inside.unwrap_or_else(|| panic!("reach {metres:e} just inside was silent"));
            assert!(
                gain.is_finite() && (0.0..=1.0).contains(&gain),
                "reach {metres:e} just inside: {gain}"
            );
        }
    }

    #[test]
    fn a_reach_of_four_metres_fades_from_two_without_a_jump() {
        let sound = reach(4.0);

        let at_near = sound.gain(2.0);
        let just_past = sound.gain(2.0 + 1e-3);

        assert_eq!(at_near, Some(1.0));
        let just_past = just_past.expect("2.001 m is inside a reach of 4 m");
        assert!(just_past <= 1.0 && just_past > 0.99, "{just_past}");
    }

    #[test]
    fn a_negative_distance_is_as_near_as_none_and_infinity_is_silent() {
        let sound = reach(8.0);

        for distance in [-1.0, -0.0, -1e30, f32::MIN] {
            assert_eq!(sound.gain(distance), Some(1.0), "at {distance} m");
        }
        for distance in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            assert_eq!(sound.gain(distance), None, "at {distance} m");
        }
    }

    #[test]
    fn with_reach_applied_twice_keeps_the_last_reach() {
        let first = reach(8.0);
        let last = reach(300.0);

        let source = crate::AudioSource::new("sounds/boom.wav")
            .with_reach(first)
            .with_reach(last);

        assert_eq!(source.reach(), Some(last));
    }
}

//! Accuracy rules: how far the player's shots stray from the crosshair.
//!
//! All angles are in radians and a spread is the half-angle of the cone the shots leave in.

use moho_core::sim_math;
use serde::{Deserialize, Serialize};

use crate::posture::Stance;

/// Cone widths for movement and rapid fire, and how fast they close.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AccuracyTuning {
    /// Spread at walking speed, in radians.
    pub walk_spread: f32,
    /// Seconds for the movement spread to close from walking to nothing, and for the fire spread
    /// to close from its cap to nothing.
    pub settle_seconds: f32,
    /// Spread each shot adds, in radians.
    pub per_shot: f32,
    /// The most spread rapid fire adds, in radians.
    pub fire_cap: f32,
    /// The most spread movement and rapid fire add up to, in radians.
    pub total_cap: f32,
    /// Radians each shot kicks the view up.
    pub kick_per_shot: f32,
    /// The most the view is kicked up, in radians; it falls from here to nothing in
    /// `settle_seconds`.
    pub kick_cap: f32,
    /// What the whole cone is multiplied by while standing.
    pub standing_cone_scale: f32,
    /// What the whole cone is multiplied by while crouched.
    pub crouched_cone_scale: f32,
    /// What the whole cone is multiplied by while lying prone.
    pub prone_cone_scale: f32,
}

/// How far the player's view is kicked up by recent shots, in radians, on top of their own aim.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Kick {
    radians: f32,
}

impl Kick {
    /// The kick, in radians up.
    pub fn radians(self) -> f32 {
        self.radians
    }

    /// This kick just after a shot leaves: `kick_per_shot` more, up to `kick_cap`.
    #[must_use]
    pub fn fired(self, tuning: &AccuracyTuning) -> Kick {
        Kick {
            radians: (self.radians + tuning.kick_per_shot).min(tuning.kick_cap),
        }
    }

    /// This kick after `dt` seconds: it falls linearly, `kick_cap` to nothing in `settle_seconds`;
    /// a settle time not above zero closes it at once.
    #[must_use]
    pub fn step(self, dt: f32, tuning: &AccuracyTuning) -> Kick {
        // A settle time not above zero divides to an infinite (or, over no time, NaN) fall,
        // and `max` below then takes nothing either way.
        let settle = tuning.settle_seconds.max(0.0);
        let fall = tuning.kick_cap / settle * dt.max(0.0);
        Kick {
            radians: settled((self.radians - fall).max(0.0)),
        }
    }
}

/// `value`, or nothing when it is below [`Accuracy::NEGLIGIBLE`]: many small float falls leave a
/// residue a hair above nothing where the settle time ends.
fn settled(value: f32) -> f32 {
    if value < Accuracy::NEGLIGIBLE {
        0.0
    } else {
        value
    }
}

/// The player's spread state, stepped once per tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Accuracy {
    movement: f32,
    fire: f32,
}

impl Accuracy {
    /// The speed ratio beyond which more speed adds no spread.
    const MAX_SPEED_RATIO: f32 = 1.5;

    /// A spread below this, in radians, is float residue: 0.1 mm of drift at 100 m.
    const NEGLIGIBLE: f32 = 1e-6;

    /// This state after `dt` seconds at `speed_ratio` times walking speed.
    ///
    /// The ratio is capped at 1.5 and an airborne player reads at least 1.0. The movement spread
    /// rises at once to `walk_spread * ratio` and falls linearly, closing from `walk_spread` to
    /// nothing in `settle_seconds`; a settle time not above zero closes at once. The fire spread
    /// falls separately, from `fire_cap` to nothing in `settle_seconds`.
    #[must_use]
    pub fn step(
        self,
        speed_ratio: f32,
        grounded: bool,
        dt: f32,
        tuning: &AccuracyTuning,
    ) -> Accuracy {
        // A ratio that is not a number (0 / 0 for a player who cannot walk) reads as no movement.
        let capped = if speed_ratio.is_nan() {
            0.0
        } else {
            speed_ratio.clamp(0.0, Self::MAX_SPEED_RATIO)
        };
        let ratio = if grounded { capped } else { capped.max(1.0) };
        // A settle time not above zero divides to an infinite (or, over no time, NaN) fall,
        // and `max` below then takes the target either way.
        let settle = tuning.settle_seconds.max(0.0);
        let dt = dt.max(0.0);
        let fall = tuning.walk_spread / settle * dt;
        let fire_fall = tuning.fire_cap / settle * dt;
        Accuracy {
            movement: (tuning.walk_spread * ratio).max(settled(self.movement - fall)),
            fire: settled((self.fire - fire_fall).max(0.0)),
        }
    }

    /// This state just after a shot leaves: the fire spread grows by `per_shot`, up to `fire_cap`.
    #[must_use]
    pub fn fired(self, tuning: &AccuracyTuning) -> Accuracy {
        Accuracy {
            fire: (self.fire + tuning.per_shot).min(tuning.fire_cap),
            ..self
        }
    }

    /// The cone's half-angle for the next shot, in radians: movement and fire spread added, up to
    /// `total_cap`, times the stance's cone scale.
    pub fn spread(self, stance: Stance, tuning: &AccuracyTuning) -> f32 {
        (self.movement + self.fire).min(tuning.total_cap) * tuning.cone_scale(stance)
    }
}

impl AccuracyTuning {
    /// The factor `stance` scales the whole cone by.
    #[must_use]
    pub fn cone_scale(&self, stance: Stance) -> f32 {
        match stance {
            Stance::Standing => self.standing_cone_scale,
            Stance::Crouched => self.crouched_cone_scale,
            Stance::Prone => self.prone_cone_scale,
        }
    }
}

/// The sideways and upward offsets `(a, b)` of a shot, as tangents off the view direction, from
/// two unit draws `u` and `v` in `[0, 1)`: uniform in a disc of radius `tan(spread)`.
pub fn disc_offset(u: f32, v: f32, spread: f32) -> (f32, f32) {
    let radius = sim_math::tan(spread) * u.sqrt();
    let angle = std::f32::consts::TAU * v;
    let (sin, cos) = sim_math::sin_cos(angle);
    (radius * cos, radius * sin)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn tuning() -> AccuracyTuning {
        AccuracyTuning {
            walk_spread: 0.02,
            settle_seconds: 0.35,
            per_shot: 0.015,
            fire_cap: 0.03,
            total_cap: 0.05,
            kick_per_shot: 0.02,
            kick_cap: 0.05,
            standing_cone_scale: 1.0,
            crouched_cone_scale: 0.7,
            prone_cone_scale: 0.5,
        }
    }

    /// The rifle's cooldown: 6 ticks of the 60 Hz tick.
    const COOLDOWN: f32 = 6.0 / 60.0;

    /// Fires `shots` shots one `COOLDOWN` apart, returning the spread before each shot.
    fn rapid_burst(shots: usize, tuning: &AccuracyTuning) -> Vec<f32> {
        let mut accuracy = Accuracy::default();
        let mut before = Vec::new();
        for _ in 0..shots {
            before.push(accuracy.spread(Stance::Standing, tuning));
            accuracy = accuracy.fired(tuning).step(0.0, true, COOLDOWN, tuning);
        }
        before
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-6,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn spread_is_walk_spread_times_the_speed_ratio() {
        let tuning = tuning();
        let table = [0.0, 0.25, 0.5, 1.0, 1.25];

        assert_eq!(
            Accuracy::default().spread(Stance::Standing, &tuning),
            0.0,
            "a settled player has no spread"
        );
        for ratio in table {
            let spread = Accuracy::default()
                .step(ratio, true, 1.0 / 60.0, &tuning)
                .spread(Stance::Standing, &tuning);

            assert_close(spread, tuning.walk_spread * ratio);
        }
    }

    #[test]
    fn movement_spread_falls_to_zero_in_settle_seconds() {
        let tuning = tuning();
        let dt = tuning.settle_seconds / 10.0;
        let mut accuracy = Accuracy::default().step(1.0, true, dt, &tuning);

        let mut spreads = Vec::new();
        for _ in 0..10 {
            accuracy = accuracy.step(0.0, true, dt, &tuning);
            spreads.push(accuracy.spread(Stance::Standing, &tuning));
        }

        for (index, spread) in spreads.iter().enumerate() {
            let remaining = (9 - index) as f32 / 10.0;
            assert_close(*spread, tuning.walk_spread * remaining);
        }
        assert_eq!(spreads[9], 0.0, "exact after the settle time");
    }

    #[test]
    fn a_step_longer_than_the_settle_time_stops_at_zero_not_below() {
        let tuning = tuning();
        let walking = Accuracy::default().step(1.0, true, 1.0 / 60.0, &tuning);

        let stopped = walking.step(0.0, true, tuning.settle_seconds * 5.0, &tuning);

        assert_eq!(stopped.spread(Stance::Standing, &tuning), 0.0);
    }

    #[test]
    fn a_slower_walk_falls_at_the_same_rate_as_a_full_one() {
        let tuning = tuning();
        let dt = 0.05;
        let walking = Accuracy::default().step(1.0, true, dt, &tuning);

        let slowed = walking.step(0.5, true, dt, &tuning);

        let fall = tuning.walk_spread / tuning.settle_seconds * dt;
        assert_close(
            slowed.spread(Stance::Standing, &tuning),
            tuning.walk_spread - fall,
        );
    }

    #[test]
    fn speed_ratio_caps_at_one_and_a_half_and_airborne_reads_at_least_walking() {
        let tuning = tuning();
        let dt = 1.0 / 60.0;
        let spread = |ratio, grounded| {
            Accuracy::default()
                .step(ratio, grounded, dt, &tuning)
                .spread(Stance::Standing, &tuning)
        };

        assert_close(spread(3.0, true), tuning.walk_spread * 1.5);
        assert_close(spread(1.5, true), tuning.walk_spread * 1.5);
        assert_close(spread(0.0, false), tuning.walk_spread);
        assert_close(spread(0.4, false), tuning.walk_spread);
        assert_close(spread(1.25, false), tuning.walk_spread * 1.25);
        assert_close(spread(3.0, false), tuning.walk_spread * 1.5);
    }

    #[test]
    fn the_draw_maps_radius_by_the_square_root_and_angle_by_a_full_turn() {
        let spread = 0.1_f32;
        let radius = spread.tan();

        let (a0, b0) = disc_offset(0.25, 0.0, spread);
        let (a1, b1) = disc_offset(0.25, 0.25, spread);
        let (a2, b2) = disc_offset(0.25, 0.5, spread);

        assert_close(a0, radius * 0.5);
        assert_close(b0, 0.0);
        assert_close(a1, 0.0);
        assert_close(b1, radius * 0.5);
        assert_close(a2, -radius * 0.5);
        assert_close(b2, 0.0);
    }

    #[test]
    fn a_ratio_that_is_not_a_number_reads_as_no_movement_and_an_infinite_one_as_the_cap() {
        let tuning = tuning();
        let from_settled = |ratio: f32, grounded: bool| {
            Accuracy::default()
                .step(ratio, grounded, 1.0 / 60.0, &tuning)
                .spread(Stance::Standing, &tuning)
        };

        assert_eq!(from_settled(f32::NAN, true), 0.0, "grounded");
        assert_close(from_settled(f32::NAN, false), tuning.walk_spread);
        assert_close(from_settled(f32::INFINITY, true), tuning.walk_spread * 1.5);
    }

    #[test]
    fn a_negative_step_never_grows_the_spread() {
        let tuning = tuning();
        let walking = Accuracy::default().step(1.0, true, 1.0 / 60.0, &tuning);

        let stepped = walking.step(0.0, true, -1.0, &tuning);

        let spread = stepped.spread(Stance::Standing, &tuning);
        assert!(
            (0.0..=tuning.walk_spread).contains(&spread),
            "spread {spread} after a negative step"
        );
    }

    #[test]
    fn each_shot_widens_the_spread_up_to_the_cap() {
        let tuning = tuning();
        // Each cooldown sheds fire_cap / settle_seconds * 0.1 s = 0.0085714 of what shots added.
        let expected = [
            0.0,
            0.015 - 0.030 / 0.35 * COOLDOWN,
            0.030 - 0.060 / 0.35 * COOLDOWN,
            0.045 - 0.090 / 0.35 * COOLDOWN,
        ];

        let before = rapid_burst(12, &tuning);

        for (shot, spread) in expected.iter().enumerate() {
            assert_close(before[shot], *spread);
        }
        assert!(
            before.windows(2).take(4).all(|pair| pair[0] < pair[1]),
            "the first five shots do not each widen: {before:?}"
        );
        let cap_reached = tuning.fire_cap - tuning.fire_cap / tuning.settle_seconds * COOLDOWN;
        for spread in &before[4..] {
            assert_close(*spread, cap_reached);
        }
        assert!(before.iter().all(|spread| *spread <= tuning.fire_cap));
    }

    #[test]
    fn fire_spread_falls_to_zero_in_settle_seconds() {
        let tuning = tuning();
        assert_ne!(
            tuning.walk_spread, tuning.fire_cap,
            "the fire fall must not be mistakable for the movement fall"
        );
        let dt = tuning.settle_seconds / 10.0;
        let mut accuracy = (0..3).fold(Accuracy::default(), |accuracy, _| accuracy.fired(&tuning));

        let mut spreads = Vec::new();
        for _ in 0..10 {
            accuracy = accuracy.step(0.0, true, dt, &tuning);
            spreads.push(accuracy.spread(Stance::Standing, &tuning));
        }

        for (index, spread) in spreads.iter().enumerate() {
            let remaining = (9 - index) as f32 / 10.0;
            assert_close(*spread, tuning.fire_cap * remaining);
        }
        let later = accuracy.step(0.0, true, dt, &tuning);
        assert_eq!(
            later.spread(Stance::Standing, &tuning),
            0.0,
            "never below nothing"
        );
    }

    #[test]
    fn fire_spread_falls_beside_movement_spread_not_with_it() {
        let tuning = tuning();
        let dt = 0.1;
        let walking_and_firing = Accuracy::default()
            .step(1.0, true, dt, &tuning)
            .fired(&tuning);

        let stopped = walking_and_firing.step(0.0, true, dt, &tuning);

        let fall = tuning.fire_cap / tuning.settle_seconds * dt;
        let movement_fall = tuning.walk_spread / tuning.settle_seconds * dt;
        assert_close(
            stopped.spread(Stance::Standing, &tuning),
            tuning.walk_spread - movement_fall + tuning.per_shot - fall,
        );
    }

    #[test]
    fn walking_while_firing_rapidly_is_wider_than_either_alone_and_no_wider_than_the_cap() {
        let tuning = tuning();
        let mut accuracy = Accuracy::default();
        let mut walking_fire = Vec::new();
        for _ in 0..5 {
            accuracy = accuracy.step(1.5, true, COOLDOWN, &tuning);
            walking_fire.push(accuracy.spread(Stance::Standing, &tuning));
            accuracy = accuracy.fired(&tuning);
        }
        let rapid_alone = rapid_burst(5, &tuning)[4];
        let walking_alone = tuning.walk_spread * 1.5;

        let third = walking_fire[2];
        let fifth = walking_fire[4];

        assert!(fifth > walking_alone, "{fifth} is not past walking");
        assert!(fifth > rapid_alone, "{fifth} is not past rapid fire");
        assert!(
            walking_alone + rapid_alone > tuning.total_cap,
            "the sum must pass the cap for this to pin it"
        );
        assert_close(fifth, tuning.total_cap);
        assert_close(third, walking_alone + 0.030 - 0.060 / 0.35 * COOLDOWN);
    }

    #[test]
    fn stepping_exactly_the_settle_time_in_ticks_leaves_no_residue_at_either_cap() {
        let tick = 1.0 / 60.0;
        for settle_seconds in [0.35_f32, 0.3, 0.25, 0.5] {
            let tuning = AccuracyTuning {
                settle_seconds,
                ..tuning()
            };
            let ticks = (settle_seconds * 60.0).round() as usize;
            let capped_burst =
                (0..5).fold(Accuracy::default(), |accuracy, _| accuracy.fired(&tuning));
            let walking_and_capped = (0..5).fold(
                Accuracy::default().step(1.0, true, tick, &tuning),
                |accuracy, _| accuracy.fired(&tuning),
            );

            for (row, start) in [
                ("fire", capped_burst),
                ("movement and fire", walking_and_capped),
            ] {
                let settled =
                    (0..ticks).fold(start, |accuracy, _| accuracy.step(0.0, true, tick, &tuning));

                assert!(
                    start.spread(Stance::Standing, &tuning) > 0.0,
                    "{row}: nothing to settle"
                );
                assert_eq!(
                    settled.spread(Stance::Standing, &tuning),
                    0.0,
                    "{row}: residue after {ticks} ticks of a {settle_seconds} s settle"
                );
            }
        }
    }

    #[test]
    fn movement_spread_falling_onto_its_floor_stops_exactly_on_it() {
        let tuning = tuning();
        let tick = 1.0 / 60.0;
        // The last ratio puts the floor under the negligible-residue snap.
        for ratio in [0.5_f32, 0.1, 2.5e-5] {
            let floor = tuning.walk_spread * ratio;
            assert!(ratio > 0.01 || floor < 1e-6, "{ratio}: floor {floor}");
            let walking = Accuracy::default().step(1.0, true, tick, &tuning);

            let settled = (0..60).fold(walking, |accuracy, _| {
                accuracy.step(ratio, true, tick, &tuning)
            });

            assert_eq!(
                settled.spread(Stance::Standing, &tuning),
                floor,
                "ratio {ratio}"
            );
        }
    }

    #[test]
    fn a_falling_spread_exactly_at_the_negligible_size_is_kept_and_one_below_it_is_dropped() {
        let negligible = Accuracy::NEGLIGIBLE;
        let at = |size: f32| AccuracyTuning {
            walk_spread: size,
            per_shot: size,
            fire_cap: 1.0,
            total_cap: 1.0,
            ..tuning()
        };

        for (row, size, kept) in [("at", negligible, true), ("below", negligible * 0.5, false)] {
            let tuning = at(size);
            let fire = Accuracy::default()
                .fired(&tuning)
                .step(0.0, true, 0.0, &tuning);
            let movement = Accuracy::default()
                .step(1.0, true, 0.0, &tuning)
                .step(0.0, true, 0.0, &tuning);

            let expected = if kept { size } else { 0.0 };
            assert_eq!(
                fire.spread(Stance::Standing, &tuning),
                expected,
                "fire {row}"
            );
            assert_eq!(
                movement.spread(Stance::Standing, &tuning),
                expected,
                "movement {row}"
            );
        }
    }

    fn libm_offset(u: f32, v: f32, spread: f32) -> (f32, f32) {
        let radius = libm::tanf(spread) * u.sqrt();
        let angle = std::f32::consts::TAU * v;
        (radius * libm::cosf(angle), radius * libm::sinf(angle))
    }

    #[test]
    fn disc_offset_matches_libm_at_a_spread_where_the_platform_differs() {
        let spread = 0.300_000_25_f32;

        let (a, b) = disc_offset(0.5, 0.125, spread);

        let (expected_a, expected_b) = libm_offset(0.5, 0.125, spread);
        assert_eq!(a.to_bits(), expected_a.to_bits());
        assert_eq!(b.to_bits(), expected_b.to_bits());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2_000))]

        #[test]
        fn disc_offset_equals_libm_bit_for_bit(
            u in 0.0f32..1.0,
            v in 0.0f32..1.0,
            spread in 0.0f32..1.0,
        ) {
            let (a, b) = disc_offset(u, v, spread);

            let (expected_a, expected_b) = libm_offset(u, v, spread);
            prop_assert_eq!(a.to_bits(), expected_a.to_bits());
            prop_assert_eq!(b.to_bits(), expected_b.to_bits());
        }
    }

    proptest! {
        #[test]
        fn fire_spread_stays_between_nothing_and_the_fire_cap(
            ops in proptest::collection::vec(
                (
                    any::<bool>(),
                    prop_oneof![Just(0.0f32), 0.0f32..0.1, Just(1.0e6f32), Just(-1.0f32)],
                ),
                0..40,
            ),
        ) {
            let tuning = tuning();
            let mut accuracy = Accuracy::default();

            for (shot, dt) in ops {
                accuracy = if shot {
                    accuracy.fired(&tuning)
                } else {
                    accuracy.step(0.0, true, dt, &tuning)
                };

                prop_assert!(
                    (0.0..=tuning.fire_cap).contains(&accuracy.fire),
                    "fire spread {} out of range",
                    accuracy.fire
                );
            }
        }
    }

    #[test]
    fn a_negative_step_never_grows_fire_spread() {
        let tuning = tuning();
        let fired = Accuracy::default().fired(&tuning);

        let stepped = fired.step(0.0, true, -1.0, &tuning);

        assert_close(stepped.spread(Stance::Standing, &tuning), tuning.per_shot);
    }

    #[test]
    fn a_settle_time_of_zero_closes_fire_spread_at_once() {
        let tuning = AccuracyTuning {
            settle_seconds: 0.0,
            ..tuning()
        };
        let fired = Accuracy::default().fired(&tuning);

        let stepped = fired.step(0.0, true, 1.0 / 60.0, &tuning);

        assert_eq!(stepped.spread(Stance::Standing, &tuning), 0.0);
    }

    #[test]
    fn a_shot_raises_the_kick() {
        let tuning = tuning();
        assert_eq!(
            Kick::default().radians(),
            0.0,
            "a settled view is not kicked"
        );

        let once = Kick::default().fired(&tuning);
        let twice = once.fired(&tuning);

        assert_close(once.radians(), tuning.kick_per_shot);
        assert_close(twice.radians(), 2.0 * tuning.kick_per_shot);
    }

    #[test]
    fn the_kick_never_passes_its_cap() {
        let tuning = tuning();

        let kick = (0..10).fold(Kick::default(), |kick, _| kick.fired(&tuning));

        assert_close(kick.radians(), tuning.kick_cap);
    }

    #[test]
    fn kick_falls_to_zero_in_settle_seconds() {
        let tuning = tuning();
        let dt = tuning.settle_seconds / 10.0;
        let mut kick = (0..3).fold(Kick::default(), |kick, _| kick.fired(&tuning));
        assert_close(kick.radians(), tuning.kick_cap);

        let mut kicks = Vec::new();
        for _ in 0..10 {
            kick = kick.step(dt, &tuning);
            kicks.push(kick.radians());
        }

        for (index, radians) in kicks.iter().enumerate() {
            let remaining = (9 - index) as f32 / 10.0;
            assert_close(*radians, tuning.kick_cap * remaining);
        }
        assert_eq!(kicks[9], 0.0, "exact after the settle time");
        assert_eq!(kick.step(dt, &tuning).radians(), 0.0, "never below nothing");
    }

    #[test]
    fn a_small_kick_falls_at_the_rate_of_the_cap_not_of_itself() {
        let tuning = tuning();
        let dt = 0.1;

        let fallen = Kick::default().fired(&tuning).step(dt, &tuning);

        let fall = tuning.kick_cap / tuning.settle_seconds * dt;
        assert_close(fallen.radians(), tuning.kick_per_shot - fall);
    }

    #[test]
    fn a_negative_step_never_grows_the_kick() {
        let tuning = tuning();
        let fired = Kick::default().fired(&tuning);

        let stepped = fired.step(-1.0, &tuning);

        assert_close(stepped.radians(), tuning.kick_per_shot);
    }

    #[test]
    fn a_settle_time_of_zero_closes_the_kick_at_once() {
        let tuning = AccuracyTuning {
            settle_seconds: 0.0,
            ..tuning()
        };
        let fired = Kick::default().fired(&tuning);

        let stepped = fired.step(1.0 / 60.0, &tuning);

        assert_eq!(stepped.radians(), 0.0);
    }

    proptest! {
        #[test]
        fn movement_and_fire_add_and_never_pass_the_total_cap(
            ratio in 0.0f32..4.0,
            shots in 0usize..12,
        ) {
            let tuning = tuning();
            let moving = Accuracy::default().step(ratio, true, 1.0 / 60.0, &tuning);

            let accuracy = (0..shots).fold(moving, |accuracy, _| accuracy.fired(&tuning));

            let movement = tuning.walk_spread * ratio.min(1.5);
            let fire = (shots as f32 * tuning.per_shot).min(tuning.fire_cap);
            let spread = accuracy.spread(Stance::Standing, &tuning);
            prop_assert!(spread <= tuning.total_cap, "{spread} past the cap");
            prop_assert!(
                (spread - (movement + fire).min(tuning.total_cap)).abs() < 1e-5,
                "{spread} for movement {movement} and fire {fire}"
            );
        }

        #[test]
        fn stance_scales_the_whole_cone(
            ratio in 0.0f32..4.0,
            shots in 0usize..12,
            scales in (0.1f32..1.0, 0.1f32..1.0, 0.1f32..1.0),
        ) {
            let tuning = AccuracyTuning {
                standing_cone_scale: scales.0,
                crouched_cone_scale: scales.1,
                prone_cone_scale: scales.2,
                ..tuning()
            };
            let moving = Accuracy::default().step(ratio, true, 1.0 / 60.0, &tuning);
            let accuracy = (0..shots).fold(moving, |accuracy, _| accuracy.fired(&tuning));
            let movement = tuning.walk_spread * ratio.min(1.5);
            let fire = (shots as f32 * tuning.per_shot).min(tuning.fire_cap);
            let cone = (movement + fire).min(tuning.total_cap);

            for (stance, scale) in [
                (Stance::Standing, scales.0),
                (Stance::Crouched, scales.1),
                (Stance::Prone, scales.2),
            ] {
                let spread = accuracy.spread(stance, &tuning);

                prop_assert!(
                    (spread - cone * scale).abs() < 1e-5,
                    "{stance:?}: {spread} is not {cone} times {scale}"
                );
            }
        }

        #[test]
        fn every_draw_lies_inside_the_cone(
            u in 0.0f32..1.0,
            v in 0.0f32..1.0,
            spread in 0.0f32..0.2,
        ) {
            let (a, b) = disc_offset(u, v, spread);

            let limit = spread.tan().powi(2);
            prop_assert!(a * a + b * b <= limit * (1.0 + 1e-5), "({a}, {b}) outside {spread}");
        }

        #[test]
        fn a_spread_of_zero_gives_exactly_the_crosshair(u in 0.0f32..1.0, v in 0.0f32..1.0) {
            prop_assert_eq!(disc_offset(u, v, 0.0), (0.0, 0.0));
        }
    }
}

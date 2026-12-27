//! The two pure impulse rules of a walker pushing loose objects (ADR-0022).

use super::{blocking_push, shove_aside, SHOVE_SPEED};
use crate::movement::Push;
use glam::Vec3;
use proptest::prelude::*;

const DT: f32 = 1.0 / 60.0;

/// The test map's push: an 80 kg walker pushing with at most 600 N, shoving up to 1 kg.
const PUSH: Push = Push {
    mass: 80.0,
    max_force: 600.0,
    shove_mass: 1.0,
};

/// `max_force × dt` of [`PUSH`]: the most impulse one object takes per tick.
const FORCE_CAP: f32 = 600.0 * DT;

fn assert_close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() <= 1e-4,
        "got {actual}, expected {expected}"
    );
}

fn assert_vec_close(actual: Vec3, expected: Vec3) {
    assert!(
        actual.abs_diff_eq(expected, 1e-4),
        "got {actual}, expected {expected}"
    );
}

mod blocking {
    use super::*;

    #[test]
    fn blocking_push_is_capped_by_force() {
        let heavy = Push {
            mass: 1000.0,
            ..PUSH
        };

        let impulse = blocking_push(&heavy, DT, 500.0, 5.0, 0.0);

        assert_close(impulse, FORCE_CAP);
    }

    #[test]
    fn blocking_push_is_capped_by_the_walkers_momentum() {
        let strong = Push {
            max_force: 1.0e6,
            ..PUSH
        };

        let impulse = blocking_push(&strong, DT, 500.0, 5.0, 0.0);

        assert_close(impulse, 80.0 * 5.0);
    }

    #[test]
    fn blocking_push_hands_over_the_inelastic_share_when_nothing_else_caps_it() {
        let strong = Push {
            max_force: 1.0e6,
            ..PUSH
        };

        let impulse = blocking_push(&strong, DT, 10.0, 5.0, 2.0);

        assert_close(impulse, 10.0 * (5.0 - 2.0));
    }

    #[test]
    fn blocking_push_is_zero_when_the_body_already_moves_away() {
        let strong = Push {
            max_force: 1.0e6,
            ..PUSH
        };

        let faster = blocking_push(&strong, DT, 10.0, 5.0, 6.0);
        let as_fast = blocking_push(&strong, DT, 10.0, 5.0, 5.0);
        let no_impact = blocking_push(&strong, DT, 10.0, 0.0, 0.0);

        assert_eq!(faster, 0.0);
        assert_eq!(as_fast, 0.0);
        assert_eq!(no_impact, 0.0);
    }

    #[test]
    fn blocking_push_grows_with_the_speed_lost_into_the_body() {
        let strong = Push {
            max_force: 1.0e6,
            ..PUSH
        };

        let slow = blocking_push(&strong, DT, 500.0, 1.0, 0.0);
        let fast = blocking_push(&strong, DT, 500.0, 3.0, 0.0);

        assert_close(slow, 80.0);
        assert_close(fast, 240.0);
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 256,
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x1466),
            ..ProptestConfig::default()
        })]

        #[test]
        fn blocking_push_never_outruns_the_walker(
            walker_mass in 1.0f32..200.0,
            max_force in 1.0f32..5000.0,
            body_mass in 0.1f32..1000.0,
            speed in 0.0f32..20.0,
            body_speed in -20.0f32..20.0,
        ) {
            let push = Push { mass: walker_mass, max_force, shove_mass: 1.0 };

            let impulse = blocking_push(&push, DT, body_mass, speed, body_speed);

            prop_assert!(impulse >= 0.0, "never pulls: {impulse}");
            prop_assert!(
                impulse <= max_force * DT + 1e-3,
                "within the force cap: {impulse}"
            );
            prop_assert!(
                impulse <= walker_mass * speed + 1e-3,
                "within the walker's momentum: {impulse}"
            );
            let after = body_speed + impulse / body_mass;
            prop_assert!(
                after <= speed.max(body_speed) + 1e-3,
                "the body leaves at {after}, faster than the walker's {speed} and its own {body_speed}"
            );
        }

        #[test]
        fn blocking_push_is_the_least_of_its_three_caps(
            walker_mass in 1.0f32..200.0,
            max_force in 1.0f32..5000.0,
            body_mass in 0.1f32..1000.0,
            speed in 0.0f32..20.0,
            body_speed in -20.0f32..20.0,
        ) {
            let push = Push { mass: walker_mass, max_force, shove_mass: 1.0 };
            let expected = (walker_mass * speed)
                .min(max_force * DT)
                .min(body_mass * (speed - body_speed).max(0.0));

            let impulse = blocking_push(&push, DT, body_mass, speed, body_speed);

            prop_assert!(
                (impulse - expected).abs() <= 1e-3 * expected.max(1.0),
                "impulse {impulse}, expected {expected}"
            );
        }
    }
}

mod shove {
    use super::*;

    #[test]
    fn shove_aside_points_away_from_the_axis() {
        let still = Vec3::ZERO;

        let east = shove_aside(&PUSH, DT, 0.2, still, Vec3::new(0.1, 0.3, 0.0), still);
        let north_west = shove_aside(&PUSH, DT, 0.2, still, Vec3::new(-2.0, 0.0, 2.0), still);

        assert_vec_close(east, Vec3::new(0.2 * SHOVE_SPEED, 0.0, 0.0));
        let diagonal = Vec3::new(-1.0, 0.0, 1.0).normalize();
        assert_vec_close(north_west, diagonal * 0.2 * SHOVE_SPEED);
    }

    #[test]
    fn shove_aside_falls_back_to_the_walk_direction() {
        let above_the_axis = Vec3::new(0.0, 0.4, 0.0);
        let walking = Vec3::new(0.0, 7.0, 3.0);

        let impulse = shove_aside(&PUSH, DT, 0.2, Vec3::ZERO, above_the_axis, walking);

        assert_vec_close(impulse, Vec3::new(0.0, 0.0, 0.2 * (3.0 + SHOVE_SPEED)));
    }

    #[test]
    fn shove_aside_adds_the_walkers_speed_along_the_push() {
        let walking = Vec3::new(0.0, 0.0, 4.0);

        let impulse = shove_aside(
            &PUSH,
            DT,
            0.2,
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 0.3),
            walking,
        );

        assert_vec_close(impulse, Vec3::new(0.0, 0.0, 0.2 * (4.0 + SHOVE_SPEED)));
    }

    #[test]
    fn shove_aside_is_capped_by_force() {
        let walking = Vec3::new(0.0, 0.0, 5.0);

        let impulse = shove_aside(
            &PUSH,
            DT,
            5.0,
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 0.3),
            walking,
        );

        assert_vec_close(impulse, Vec3::new(0.0, 0.0, FORCE_CAP));
    }

    #[test]
    fn shove_aside_is_zero_when_the_body_already_moves_away_faster() {
        let walking = Vec3::new(0.0, 0.0, 3.0);
        let body = Vec3::new(0.0, 1.0, 4.0);

        let impulse = shove_aside(&PUSH, DT, 0.2, body, Vec3::new(0.0, 0.0, 0.3), walking);

        assert_eq!(impulse, Vec3::ZERO);
    }

    #[test]
    fn shove_aside_ignores_a_walker_moving_away_from_the_body() {
        let walking_away = Vec3::new(0.0, 0.0, -2.0);

        let impulse = shove_aside(
            &PUSH,
            DT,
            0.2,
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 0.3),
            walking_away,
        );

        assert_eq!(impulse, Vec3::ZERO);
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 256,
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x1467),
            ..ProptestConfig::default()
        })]

        #[test]
        fn shove_aside_is_horizontal_and_within_the_force_cap(
            body_mass in 0.01f32..1.0,
            body_velocity in (-5.0f32..5.0, -5.0f32..5.0, -5.0f32..5.0),
            to_body in (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0),
            walker_velocity in (-8.0f32..8.0, -8.0f32..8.0, -8.0f32..8.0),
        ) {
            let to_body = Vec3::new(to_body.0, to_body.1, to_body.2);
            let walker_velocity = Vec3::new(walker_velocity.0, walker_velocity.1, walker_velocity.2);
            let body_velocity = Vec3::new(body_velocity.0, body_velocity.1, body_velocity.2);

            let impulse = shove_aside(&PUSH, DT, body_mass, body_velocity, to_body, walker_velocity);

            prop_assert!(impulse.y == 0.0, "horizontal: {impulse}");
            prop_assert!(impulse.length() <= FORCE_CAP + 1e-4, "force cap: {impulse}");
        }
    }
}

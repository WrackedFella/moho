//! Rounds in flight: the stepped integrator behind a fired round, and the tester's gravity
//! scale. Platform-free; the cast that decides what a step strikes lives with the caller.

use glam::Vec3;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Speed in m/s at or below which a round is spent.
pub const MIN_SPEED: f32 = 100.0;

/// Gravity in m/s² at a gravity scale of 1.
pub const STANDARD_GRAVITY: f32 = 9.81;

/// The largest gravity scale a tester can set.
pub const MAX_GRAVITY_SCALE: f32 = 1000.0;

/// What a round flies like.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ballistics {
    /// Speed at the muzzle, in m/s.
    pub muzzle_velocity: f32,
    /// Speed lost per second as a fraction of the speed, in 1/s.
    pub drag: f32,
}

/// A round in the air: where it is and how it moves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Flight {
    /// Position in metres.
    pub position: Vec3,
    /// Velocity in m/s.
    pub velocity: Vec3,
}

impl Flight {
    /// A round leaving `origin` along `direction` (any length) at the muzzle velocity.
    #[must_use]
    pub fn fired(_origin: Vec3, _direction: Vec3, _ballistics: &Ballistics) -> Self {
        todo!("ballistics::Flight::fired")
    }

    /// The flight one `dt` later under `gravity` (m/s²).
    #[must_use]
    pub fn step(&self, _ballistics: &Ballistics, _gravity: f32, _dt: f32) -> Self {
        todo!("ballistics::Flight::step")
    }

    /// Whether the round has slowed to [`MIN_SPEED`] or below.
    #[must_use]
    pub fn is_spent(&self) -> bool {
        todo!("ballistics::Flight::is_spent")
    }
}

/// Why a gravity scale was refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[non_exhaustive]
pub enum GravityScaleError {
    /// Negative, not finite, or above [`MAX_GRAVITY_SCALE`].
    #[error("a gravity scale is from 0 to {MAX_GRAVITY_SCALE}, got {value}")]
    OutOfRange {
        /// The value given.
        value: f32,
    },
}

/// How many times standard gravity pulls on rounds; 1 by default.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f32", into = "f32")]
pub struct GravityScale(f32);

impl GravityScale {
    /// A scale of `scale`.
    ///
    /// # Errors
    ///
    /// [`GravityScaleError::OutOfRange`] when `scale` is negative, not finite or above
    /// [`MAX_GRAVITY_SCALE`].
    pub fn new(_scale: f32) -> Result<Self, GravityScaleError> {
        todo!("ballistics::GravityScale::new")
    }

    /// The gravity in m/s² a round feels at this scale.
    #[must_use]
    pub fn gravity(self) -> f32 {
        todo!("ballistics::GravityScale::gravity")
    }
}

impl Default for GravityScale {
    fn default() -> Self {
        Self(0.0)
    }
}

impl TryFrom<f32> for GravityScale {
    type Error = GravityScaleError;

    fn try_from(scale: f32) -> Result<Self, Self::Error> {
        Self::new(scale)
    }
}

impl From<GravityScale> for f32 {
    fn from(scale: GravityScale) -> Self {
        scale.0
    }
}

/// The box a round may fly in; a round that leaves it is gone.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FlightBounds {
    /// The corner with the smallest coordinates.
    pub min: Vec3,
    /// The corner with the largest coordinates.
    pub max: Vec3,
}

impl FlightBounds {
    /// The box around `points`, grown by `margin` metres on every side.
    #[must_use]
    pub fn around(_points: impl IntoIterator<Item = Vec3>, _margin: f32) -> Self {
        todo!("ballistics::FlightBounds::around")
    }

    /// Whether `point` is inside the box or on its surface.
    #[must_use]
    pub fn contains(&self, _point: Vec3) -> bool {
        todo!("ballistics::FlightBounds::contains")
    }

    /// The length of the box diagonal.
    #[must_use]
    pub fn reach(&self) -> f32 {
        todo!("ballistics::FlightBounds::reach")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    const DT: f32 = 1.0 / 60.0;

    fn ball(muzzle_velocity: f32, drag: f32) -> Ballistics {
        Ballistics {
            muzzle_velocity,
            drag,
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() <= 1e-3 * b.abs().max(1.0)
    }

    #[test]
    fn a_step_without_gravity_or_drag_moves_at_the_muzzle_velocity() {
        let ballistics = ball(940.0, 0.0);
        let flight = Flight::fired(Vec3::new(1.0, 2.0, 3.0), Vec3::X, &ballistics);

        let next = flight.step(&ballistics, 0.0, DT);

        assert_eq!(next.velocity, Vec3::new(940.0, 0.0, 0.0));
        assert!(close(next.position.x, 1.0 + 940.0 * DT), "{next:?}");
        assert!(close(next.position.y, 2.0), "{next:?}");
        assert!(close(next.position.z, 3.0), "{next:?}");
    }

    #[test]
    fn a_step_applies_drag_then_gravity_then_moves_by_the_new_velocity() {
        let ballistics = ball(940.0, 1.0);
        let flight = Flight::fired(Vec3::ZERO, Vec3::X, &ballistics);

        let next = flight.step(&ballistics, 9.81, 0.1);

        assert!(close(next.velocity.x, 846.0), "{next:?}");
        assert!(close(next.velocity.y, -0.981), "{next:?}");
        assert!(close(next.position.x, 84.6), "{next:?}");
        assert!(close(next.position.y, -0.0981), "{next:?}");
        assert!(close(next.position.z, 0.0), "{next:?}");
    }

    #[test]
    fn gravity_changes_only_the_vertical_velocity() {
        let ballistics = ball(500.0, 0.0);
        let flight = Flight::fired(Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0), &ballistics);

        let next = flight.step(&ballistics, 9.81, 0.5);

        assert_eq!(next.velocity.x, flight.velocity.x);
        assert_eq!(next.velocity.z, flight.velocity.z);
        assert!(close(next.velocity.y, -4.905), "{next:?}");
        assert!(close(next.position.y, -2.4525), "{next:?}");
    }

    #[test]
    fn drag_past_one_step_stops_the_round_and_never_reverses_it() {
        let ballistics = ball(940.0, 100.0);
        let flight = Flight::fired(Vec3::new(1.0, 2.0, 3.0), Vec3::X, &ballistics);

        let next = flight.step(&ballistics, 0.0, 0.02);

        assert_eq!(next.velocity, Vec3::ZERO);
        assert_eq!(next.position, flight.position);
    }

    #[test]
    fn drag_that_takes_exactly_all_the_speed_in_a_step_stops_the_round() {
        let ballistics = ball(940.0, 2.0);
        let flight = Flight::fired(Vec3::ZERO, Vec3::X, &ballistics);

        let next = flight.step(&ballistics, 0.0, 0.5);

        assert_eq!(next.velocity, Vec3::ZERO);
    }

    proptest! {
        #[test]
        fn without_gravity_speed_never_grows(
            muzzle in 100.0f32..2000.0,
            drag in 0.0f32..200.0,
            dt in 0.001f32..0.1,
            x in -1.0f32..1.0,
            y in -1.0f32..1.0,
            z in -1.0f32..1.0,
        ) {
            prop_assume!(Vec3::new(x, y, z).length() > 0.1);
            let ballistics = ball(muzzle, drag);
            let flight = Flight::fired(Vec3::ZERO, Vec3::new(x, y, z), &ballistics);

            let next = flight.step(&ballistics, 0.0, dt);

            prop_assert!(
                next.velocity.length() <= flight.velocity.length() * (1.0 + 1e-5),
                "{flight:?} -> {next:?}"
            );
        }

        #[test]
        fn a_larger_gravity_scale_drops_a_round_further(
            low in 0.0f32..500.0,
            extra in 0.5f32..500.0,
            steps in 1usize..30,
        ) {
            let ballistics = ball(940.0, 1.0);
            let fly = |scale: f32| {
                let gravity = GravityScale::new(scale).expect("in range").gravity();
                let mut flight = Flight::fired(Vec3::ZERO, Vec3::X, &ballistics);
                for _ in 0..steps {
                    flight = flight.step(&ballistics, gravity, DT);
                }
                flight.position.y
            };

            prop_assert!(fly(low + extra) < fly(low));
        }
    }

    #[test]
    fn a_flight_at_the_minimum_speed_is_spent() {
        let at = |speed: f32| Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(0.0, speed, 0.0),
        };

        assert!(at(MIN_SPEED).is_spent());
        assert!(at(MIN_SPEED - 0.01).is_spent());
        assert!(at(0.0).is_spent());
        assert!(!at(MIN_SPEED + 0.01).is_spent());
    }

    #[test]
    fn gravity_scale_accepts_0_and_refuses_negative_and_non_finite() {
        let zero = GravityScale::new(0.0).expect("0 turns drop off");

        assert_eq!(zero.gravity(), 0.0);
        for bad in [-0.1, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(GravityScale::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn gravity_scale_defaults_to_1() {
        assert_eq!(GravityScale::default().gravity(), STANDARD_GRAVITY);
        assert_eq!(GravityScale::default(), GravityScale::new(1.0).unwrap());
    }

    #[test]
    fn gravity_scale_refuses_more_than_1000() {
        let top = GravityScale::new(MAX_GRAVITY_SCALE);
        let over = GravityScale::new(MAX_GRAVITY_SCALE + 0.1);

        assert_eq!(MAX_GRAVITY_SCALE, 1000.0);
        assert!(top.is_ok(), "{top:?}");
        assert!(over.is_err(), "{over:?}");
    }

    #[test]
    fn round_gravity_is_standard_gravity_times_the_scale() {
        let at = |scale: f32| GravityScale::new(scale).expect("in range").gravity();

        assert_eq!(STANDARD_GRAVITY, 9.81);
        assert_eq!(at(1.0), 9.81);
        assert_eq!(at(30.0), 9.81 * 30.0);
    }

    #[test]
    fn a_gravity_scale_reads_through_the_same_check_as_new() {
        let thirty: GravityScale = serde_json::from_value(json!(30.0)).expect("30 is valid");
        let negative = serde_json::from_value::<GravityScale>(json!(-1.0));
        let huge = serde_json::from_value::<GravityScale>(json!(1000.5));

        assert_eq!(thirty, GravityScale::new(30.0).unwrap());
        assert!(negative.is_err(), "{negative:?}");
        assert!(huge.is_err(), "{huge:?}");
    }

    #[test]
    fn a_flight_survives_a_serde_round_trip() {
        let flight = Flight {
            position: Vec3::new(1.0, 2.0, 3.0),
            velocity: Vec3::new(-4.0, 5.0, 6.5),
        };

        let back: Flight =
            serde_json::from_value(serde_json::to_value(flight).unwrap()).expect("reads back");

        assert_eq!(back, flight);
    }

    #[test]
    fn flight_bounds_contain_their_points_grown_by_the_margin() {
        let bounds = FlightBounds::around(
            [
                Vec3::ZERO,
                Vec3::new(10.0, 20.0, 30.0),
                Vec3::new(4.0, 5.0, 6.0),
            ],
            5.0,
        );

        assert_eq!(bounds.min, Vec3::splat(-5.0));
        assert_eq!(bounds.max, Vec3::new(15.0, 25.0, 35.0));
        assert!(bounds.contains(Vec3::new(5.0, 5.0, 5.0)));
        assert!(bounds.contains(Vec3::new(-5.0, -5.0, -5.0)), "corner");
        assert!(bounds.contains(Vec3::new(15.0, 25.0, 35.0)), "corner");
        assert!(bounds.contains(Vec3::new(15.0, 0.0, 0.0)), "on a face");
        assert!(!bounds.contains(Vec3::new(-5.01, 0.0, 0.0)));
        assert!(!bounds.contains(Vec3::new(15.01, 0.0, 0.0)));
        assert!(!bounds.contains(Vec3::new(0.0, -5.01, 0.0)));
        assert!(!bounds.contains(Vec3::new(0.0, 25.01, 0.0)));
        assert!(!bounds.contains(Vec3::new(0.0, 0.0, -5.01)));
        assert!(!bounds.contains(Vec3::new(0.0, 0.0, 35.01)));
    }

    #[test]
    fn reach_is_the_box_diagonal() {
        let points = [Vec3::ZERO, Vec3::new(2.0, 3.0, 6.0)];

        let bare = FlightBounds::around(points, 0.0);
        let grown = FlightBounds::around(points, 1.0);

        assert!(close(bare.reach(), 7.0), "{}", bare.reach());
        assert!(close(grown.reach(), 105.0_f32.sqrt()), "{}", grown.reach());
    }

    #[test]
    fn a_fired_flight_has_the_muzzle_speed_along_a_non_unit_direction() {
        let ballistics = ball(940.0, 1.0);

        let flight = Flight::fired(
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::new(0.0, 30.0, 40.0),
            &ballistics,
        );

        assert_eq!(flight.position, Vec3::new(1.0, 2.0, 3.0));
        assert!(close(flight.velocity.length(), 940.0), "{flight:?}");
        assert!(close(flight.velocity.y, 564.0), "{flight:?}");
        assert!(close(flight.velocity.z, 752.0), "{flight:?}");
        assert!(close(flight.velocity.x, 0.0), "{flight:?}");
    }
}

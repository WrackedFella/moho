//! Rounds in flight: a round's numbers, its stepped path under gravity and drag, and the
//! box a round may fly in.

use glam::Vec3;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Standard gravity, in metres per second squared.
pub const STANDARD_GRAVITY: f32 = 9.81;

/// The largest gravity scale a tester may set.
pub const MAX_GRAVITY_SCALE: f32 = 1000.0;

/// The speed, in metres per second, at or below which a round is spent.
pub const MIN_SPEED: f32 = 100.0;

/// A round's flight numbers, read from its definition.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ballistics {
    /// Speed at the muzzle, in metres per second.
    pub muzzle_velocity: f32,
    /// Speed lost to drag, per second.
    pub drag: f32,
}

/// Where a round is and how it is moving.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Flight {
    /// Position, in metres.
    pub position: Vec3,
    /// Velocity, in metres per second.
    pub velocity: Vec3,
}

impl Flight {
    /// A round leaving `origin` along `direction` (any length) at its muzzle velocity.
    #[must_use]
    pub fn fired(origin: Vec3, direction: Vec3, ballistics: &Ballistics) -> Self {
        Self {
            position: origin,
            velocity: direction.normalize_or_zero() * ballistics.muzzle_velocity,
        }
    }

    /// The flight one step of `dt` seconds later, under `gravity` (m/s squared) and the drag
    /// of `ballistics`.
    #[must_use]
    pub fn step(&self, ballistics: &Ballistics, gravity: f32, dt: f32) -> Self {
        let kept = (1.0 - ballistics.drag * dt).max(0.0);
        let velocity = self.velocity * kept - Vec3::Y * (gravity * dt);
        Self {
            position: self.position + velocity * dt,
            velocity,
        }
    }

    /// Whether the round is at or below [`MIN_SPEED`].
    #[must_use]
    pub fn is_spent(&self) -> bool {
        self.velocity.length_squared() <= MIN_SPEED * MIN_SPEED
    }
}

/// Why a gravity scale was refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[error("gravity scale must be from 0 to {MAX_GRAVITY_SCALE}, got {0}")]
pub struct GravityScaleError(pub f32);

/// A tester's multiplier on the gravity that acts on rounds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f32")]
pub struct GravityScale(f32);

impl GravityScale {
    /// A scale of `scale`.
    ///
    /// # Errors
    ///
    /// [`GravityScaleError`] when `scale` is negative, not finite or above
    /// [`MAX_GRAVITY_SCALE`].
    pub fn new(scale: f32) -> Result<Self, GravityScaleError> {
        if scale.is_finite() && (0.0..=MAX_GRAVITY_SCALE).contains(&scale) {
            Ok(Self(scale))
        } else {
            Err(GravityScaleError(scale))
        }
    }

    /// The gravity this scale gives, in metres per second squared.
    #[must_use]
    pub fn gravity(self) -> f32 {
        STANDARD_GRAVITY * self.0
    }
}

impl TryFrom<f32> for GravityScale {
    type Error = GravityScaleError;

    fn try_from(scale: f32) -> Result<Self, Self::Error> {
        Self::new(scale)
    }
}

impl Default for GravityScale {
    fn default() -> Self {
        Self(1.0)
    }
}

/// The box a round may fly in; a round that leaves it ends.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FlightBounds {
    /// The corner with the smallest coordinates.
    pub min: Vec3,
    /// The corner with the largest coordinates.
    pub max: Vec3,
}

impl FlightBounds {
    /// The box around `points`, grown by `margin` metres on every side. With no points the box
    /// is inverted and contains nothing.
    #[must_use]
    pub fn around(points: impl IntoIterator<Item = Vec3>, margin: f32) -> Self {
        let (min, max) = points
            .into_iter()
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(min, max), point| {
                (min.min(point), max.max(point))
            });
        Self {
            min: min - Vec3::splat(margin),
            max: max + Vec3::splat(margin),
        }
    }

    /// Whether `point` is inside the box or on a face.
    #[must_use]
    pub fn contains(&self, point: Vec3) -> bool {
        point.cmpge(self.min).all() && point.cmple(self.max).all()
    }

    /// The box's diagonal: the farthest a straight line inside it can run.
    #[must_use]
    pub fn reach(&self) -> f32 {
        (self.max - self.min).length()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    const DT: f32 = 1.0 / 60.0;

    fn rifle_round() -> Ballistics {
        Ballistics {
            muzzle_velocity: 940.0,
            drag: 1.0,
        }
    }

    fn vacuum_round() -> Ballistics {
        Ballistics {
            muzzle_velocity: 940.0,
            drag: 0.0,
        }
    }

    fn assert_near(actual: Vec3, expected: Vec3, tolerance: f32) {
        assert!(
            (actual - expected).abs().max_element() <= tolerance,
            "{actual} is not within {tolerance} of {expected}"
        );
    }

    fn scale(value: f32) -> GravityScale {
        GravityScale::new(value).expect("the test scale is valid")
    }

    #[test]
    fn a_step_without_gravity_or_drag_moves_at_the_muzzle_velocity() {
        let origin = Vec3::new(1.0, 2.0, 3.0);
        let flight = Flight::fired(origin, Vec3::X, &vacuum_round());

        let next = flight.step(&vacuum_round(), 0.0, DT);

        assert_eq!(next.velocity, Vec3::new(940.0, 0.0, 0.0));
        assert_near(next.position, origin + Vec3::X * (940.0 * DT), 1e-3);
    }

    #[test]
    fn gravity_changes_only_the_vertical_velocity() {
        let flight = Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(300.0, 50.0, -20.0),
        };

        let next = flight.step(&vacuum_round(), 10.0, 0.1);

        assert_eq!(next.velocity.x, 300.0);
        assert_eq!(next.velocity.z, -20.0);
        assert!((next.velocity.y - 49.0).abs() < 1e-4, "{}", next.velocity.y);
        assert_near(next.position, Vec3::new(30.0, 4.9, -2.0), 1e-3);
    }

    #[test]
    fn drag_past_one_step_stops_the_round_and_never_reverses_it() {
        let heavy = Ballistics {
            muzzle_velocity: 940.0,
            drag: 100.0,
        };
        let flight = Flight {
            position: Vec3::new(5.0, 5.0, 5.0),
            velocity: Vec3::new(200.0, -30.0, 40.0),
        };

        let next = flight.step(&heavy, 0.0, 0.1);

        assert_eq!(next.velocity, Vec3::ZERO);
        assert_eq!(next.position, flight.position);
    }

    #[test]
    fn drag_slows_a_round_by_the_fraction_of_a_second_it_flies() {
        let flight = Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(800.0, 0.0, 0.0),
        };
        let drag = Ballistics {
            muzzle_velocity: 800.0,
            drag: 2.0,
        };

        let next = flight.step(&drag, 0.0, 0.25);

        assert!(
            (next.velocity.x - 400.0).abs() < 1e-3,
            "{}",
            next.velocity.x
        );
        assert!(
            (next.position.x - 100.0).abs() < 1e-2,
            "{}",
            next.position.x
        );
    }

    #[test]
    fn a_flight_at_the_minimum_speed_is_spent() {
        let at = |speed: f32| Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(0.0, 0.0, -speed),
        };

        assert!(at(MIN_SPEED).is_spent());
        assert!(at(MIN_SPEED - 1.0).is_spent());
        assert!(at(0.0).is_spent());
        assert!(!at(MIN_SPEED + 0.5).is_spent());
        assert!(!at(940.0).is_spent());
    }

    #[test]
    fn a_fired_flight_has_the_muzzle_speed_along_a_non_unit_direction() {
        let origin = Vec3::new(0.0, 1.6, 0.0);

        let flight = Flight::fired(origin, Vec3::new(3.0, 0.0, 4.0), &rifle_round());

        assert_eq!(flight.position, origin);
        assert_near(flight.velocity, Vec3::new(564.0, 0.0, 752.0), 1e-2);
        assert!((flight.velocity.length() - 940.0).abs() < 1e-2);
    }

    #[test]
    fn gravity_scale_accepts_0_and_refuses_negative_and_non_finite() {
        assert!(GravityScale::new(0.0).is_ok());
        assert!(GravityScale::new(30.0).is_ok());
        for bad in [-0.1, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let result = GravityScale::new(bad);

            assert!(result.is_err(), "{bad} was accepted: {result:?}");
        }
    }

    #[test]
    fn gravity_scale_refuses_more_than_1000() {
        assert!(GravityScale::new(MAX_GRAVITY_SCALE).is_ok());
        assert!(GravityScale::new(1000.1).is_err());
        assert!(GravityScale::new(f32::MAX).is_err());
    }

    #[test]
    fn gravity_scale_defaults_to_1() {
        assert_eq!(GravityScale::default(), scale(1.0));
        assert_eq!(GravityScale::default().gravity(), STANDARD_GRAVITY);
    }

    #[test]
    fn gravity_scale_is_checked_when_deserialized() {
        let good: GravityScale = serde_json::from_value(json!(30.0)).expect("30 is valid");
        let negative = serde_json::from_value::<GravityScale>(json!(-1.0));
        let huge = serde_json::from_value::<GravityScale>(json!(2000.0));
        let infinite = serde_json::from_value::<GravityScale>(json!(1e39));

        assert_eq!(good, scale(30.0));
        assert!(negative.is_err(), "{negative:?}");
        assert!(huge.is_err(), "{huge:?}");
        assert!(infinite.is_err(), "{infinite:?}");
    }

    #[test]
    fn gravity_scale_survives_a_serde_round_trip() {
        let original = scale(7.5);

        let text = serde_json::to_string(&original).expect("a scale serializes");
        let back: GravityScale = serde_json::from_str(&text).expect("a scale deserializes");

        assert_eq!(back, original);
    }

    #[test]
    fn round_gravity_is_standard_gravity_times_the_scale() {
        assert_eq!(scale(1.0).gravity(), 9.81);
        assert_eq!(scale(30.0).gravity(), 9.81_f32 * 30.0);
        assert_eq!(scale(0.0).gravity(), 0.0);
    }

    #[test]
    fn flight_bounds_contain_their_points_grown_by_the_margin() {
        let bounds = FlightBounds::around(
            [Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 5.0, -20.0)],
            100.0,
        );

        assert_eq!(bounds.min, Vec3::new(-100.0, -100.0, -120.0));
        assert_eq!(bounds.max, Vec3::new(110.0, 105.0, 100.0));
        assert!(bounds.contains(Vec3::new(5.0, 2.0, -10.0)));
        assert!(bounds.contains(bounds.min));
        assert!(bounds.contains(bounds.max));
        assert!(bounds.contains(Vec3::new(110.0, 0.0, 0.0)), "on a face");
        assert!(bounds.contains(Vec3::new(0.0, -100.0, 0.0)), "on a face");
        assert!(bounds.contains(Vec3::new(0.0, 0.0, -120.0)), "on a face");
        for outside in [
            Vec3::new(110.01, 0.0, 0.0),
            Vec3::new(-100.01, 0.0, 0.0),
            Vec3::new(0.0, 105.01, 0.0),
            Vec3::new(0.0, -100.01, 0.0),
            Vec3::new(0.0, 0.0, 100.01),
            Vec3::new(0.0, 0.0, -120.01),
        ] {
            assert!(!bounds.contains(outside), "{outside} should be outside");
        }
    }

    #[test]
    fn reach_is_the_box_diagonal() {
        let flat = FlightBounds::around([Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 0.0);
        let grown = FlightBounds::around([Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 1.0);

        assert!((flat.reach() - 13.0).abs() < 1e-4, "{}", flat.reach());
        assert!(
            (grown.reach() - 257.0_f32.sqrt()).abs() < 1e-4,
            "{}",
            grown.reach()
        );
    }

    proptest! {
        #[test]
        fn without_gravity_speed_never_grows(
            vx in -1500.0f32..1500.0,
            vy in -1500.0f32..1500.0,
            vz in -1500.0f32..1500.0,
            drag in 0.0f32..50.0,
            dt in 0.0005f32..0.1,
        ) {
            let flight = Flight { position: Vec3::ZERO, velocity: Vec3::new(vx, vy, vz) };
            let round = Ballistics { muzzle_velocity: 940.0, drag };

            let next = flight.step(&round, 0.0, dt);

            prop_assert!(
                next.velocity.length() <= flight.velocity.length() * (1.0 + 1e-6),
                "{} grew to {}", flight.velocity.length(), next.velocity.length()
            );
        }

        #[test]
        fn a_larger_gravity_scale_drops_a_round_further(
            low in 0.0f32..400.0,
            extra in 0.5f32..400.0,
            steps in 1usize..30,
            drag in 0.0f32..3.0,
        ) {
            let round = Ballistics { muzzle_velocity: 940.0, drag };
            let fly = |scale: f32| {
                let gravity = GravityScale::new(scale).expect("in range").gravity();
                let mut flight = Flight::fired(Vec3::new(0.0, 1.6, 0.0), Vec3::NEG_Z, &round);
                for _ in 0..steps {
                    flight = flight.step(&round, gravity, DT);
                }
                flight.position.y
            };

            let lighter = fly(low);
            let heavier = fly(low + extra);

            prop_assert!(heavier < lighter, "{heavier} is not below {lighter}");
        }
    }
}

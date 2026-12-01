//! Rounds in flight: the stepped flight of one round under gravity and drag, the gravity scale
//! a tester sets, and the box a round may fly in.

use glam::Vec3;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Standard gravity, in m/s².
pub const STANDARD_GRAVITY: f32 = 9.81;

/// The largest gravity scale a tester can set.
pub const MAX_GRAVITY_SCALE: f32 = 1000.0;

/// A flight at or below this speed, in m/s, is spent.
pub const MIN_SPEED: f32 = 100.0;

/// What a round does in the air.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ballistics {
    /// Speed at the muzzle, in m/s.
    pub muzzle_velocity: f32,
    /// Speed lost to the air, in 1/s.
    pub drag: f32,
}

/// Where a round is and how it moves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Flight {
    /// Position, in metres.
    pub position: Vec3,
    /// Velocity, in m/s.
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

    /// The flight one step of `dt` seconds later under `gravity` (m/s², positive down).
    #[must_use]
    pub fn step(&self, ballistics: &Ballistics, gravity: f32, dt: f32) -> Self {
        let kept = (1.0 - ballistics.drag * dt).max(0.0);
        let velocity = self.velocity * kept - Vec3::Y * gravity * dt;
        Self {
            position: self.position + velocity * dt,
            velocity,
        }
    }

    /// Whether the round is at or below [`MIN_SPEED`].
    #[must_use]
    pub fn is_spent(&self) -> bool {
        self.velocity.length() <= MIN_SPEED
    }
}

/// How many times standard gravity pulls rounds; the world and the player are not scaled.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f32", into = "f32")]
pub struct GravityScale(f32);

/// Why a gravity scale was refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[non_exhaustive]
pub enum GravityScaleError {
    /// Negative, not finite or above [`MAX_GRAVITY_SCALE`].
    #[error("a gravity scale is from 0 to {MAX_GRAVITY_SCALE}, got {0}")]
    OutOfRange(f32),
}

impl GravityScale {
    /// A scale of `scale`.
    ///
    /// # Errors
    ///
    /// [`GravityScaleError::OutOfRange`] when it is negative, not finite or above
    /// [`MAX_GRAVITY_SCALE`].
    pub fn new(scale: f32) -> Result<Self, GravityScaleError> {
        if scale.is_finite() && (0.0..=MAX_GRAVITY_SCALE).contains(&scale) {
            Ok(Self(scale))
        } else {
            Err(GravityScaleError::OutOfRange(scale))
        }
    }

    /// The gravity a round feels, in m/s²: [`STANDARD_GRAVITY`] times the scale.
    #[must_use]
    pub fn gravity(self) -> f32 {
        STANDARD_GRAVITY * self.0
    }
}

impl Default for GravityScale {
    fn default() -> Self {
        Self(1.0)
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

/// The box a round may fly in; a round that leaves it ends.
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
    pub fn around(points: &[Vec3], margin: f32) -> Self {
        let (min, max) = points.iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(min, max), &point| (min.min(point), max.max(point)),
        );
        Self {
            min: min - Vec3::splat(margin),
            max: max + Vec3::splat(margin),
        }
    }

    /// Whether `point` is inside the box or on a face of it.
    #[must_use]
    pub fn contains(&self, point: Vec3) -> bool {
        point.cmpge(self.min).all() && point.cmple(self.max).all()
    }

    /// The length of the box diagonal: the longest straight line inside it.
    #[must_use]
    pub fn reach(&self) -> f32 {
        (self.max - self.min).length()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const DT: f32 = 1.0 / 60.0;

    fn rifle_round() -> Ballistics {
        Ballistics {
            muzzle_velocity: 940.0,
            drag: 1.0,
        }
    }

    fn vacuum(muzzle_velocity: f32) -> Ballistics {
        Ballistics {
            muzzle_velocity,
            drag: 0.0,
        }
    }

    fn near(a: Vec3, b: Vec3, tolerance: f32) -> bool {
        a.abs_diff_eq(b, tolerance)
    }

    #[test]
    fn a_step_without_gravity_or_drag_moves_at_the_muzzle_velocity() {
        let origin = Vec3::new(1.0, 2.0, 3.0);
        let flight = Flight::fired(origin, Vec3::Z, &vacuum(940.0));

        let next = flight.step(&vacuum(940.0), 0.0, DT);

        assert_eq!(next.velocity, Vec3::new(0.0, 0.0, 940.0));
        assert!(
            near(next.position, origin + Vec3::Z * (940.0 * DT), 1e-3),
            "{next:?}"
        );
    }

    #[test]
    fn a_step_applies_the_drag_to_the_speed_before_it_moves() {
        let ballistics = Ballistics {
            muzzle_velocity: 900.0,
            drag: 6.0,
        };
        let flight = Flight::fired(Vec3::ZERO, Vec3::X, &ballistics);

        let next = flight.step(&ballistics, 0.0, 0.1);

        let slowed = 900.0 * (1.0 - 6.0 * 0.1);
        assert!(
            near(next.velocity, Vec3::new(slowed, 0.0, 0.0), 1e-2),
            "{next:?}"
        );
        assert!(
            near(next.position, Vec3::new(slowed * 0.1, 0.0, 0.0), 1e-2),
            "the position moves by the new velocity: {next:?}"
        );
    }

    #[test]
    fn gravity_changes_only_the_vertical_velocity() {
        let ballistics = vacuum(500.0);
        let flight = Flight {
            position: Vec3::new(0.0, 10.0, 0.0),
            velocity: Vec3::new(300.0, 3.0, -400.0),
        };

        let next = flight.step(&ballistics, 9.81, 0.1);

        assert_eq!(next.velocity.x, 300.0);
        assert_eq!(next.velocity.z, -400.0);
        assert!((next.velocity.y - (3.0 - 0.981)).abs() < 1e-4, "{next:?}");
        assert!(
            (next.position.y - (10.0 + next.velocity.y * 0.1)).abs() < 1e-4,
            "{next:?}"
        );
    }

    #[test]
    fn drag_past_one_step_stops_the_round_and_never_reverses_it() {
        let ballistics = Ballistics {
            muzzle_velocity: 940.0,
            drag: 100.0,
        };
        let flight = Flight::fired(Vec3::new(1.0, 2.0, 3.0), Vec3::Z, &ballistics);

        let past = flight.step(&ballistics, 0.0, 0.02);
        let exact = Ballistics {
            muzzle_velocity: 940.0,
            drag: 64.0,
        };
        let exactly = flight.step(&exact, 0.0, 1.0 / 64.0);

        assert_eq!(past.velocity, Vec3::ZERO);
        assert_eq!(past.position, flight.position);
        assert_eq!(exactly.velocity, Vec3::ZERO);
    }

    #[test]
    fn a_stopped_round_under_gravity_only_falls() {
        let ballistics = Ballistics {
            muzzle_velocity: 940.0,
            drag: 100.0,
        };
        let flight = Flight::fired(Vec3::ZERO, Vec3::Z, &ballistics);

        let next = flight.step(&ballistics, 10.0, 0.02);

        assert_eq!(next.velocity.x, 0.0);
        assert_eq!(next.velocity.z, 0.0);
        assert!((next.velocity.y + 0.2).abs() < 1e-5, "{next:?}");
    }

    #[test]
    fn a_flight_at_the_minimum_speed_is_spent() {
        let at = |speed: f32| Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(0.0, 0.0, speed),
        };

        assert!(at(MIN_SPEED).is_spent());
        assert!(at(MIN_SPEED - 0.01).is_spent());
        assert!(at(0.0).is_spent());
        assert!(!at(MIN_SPEED + 0.01).is_spent());
        assert_eq!(MIN_SPEED, 100.0);
    }

    #[test]
    fn a_flight_is_spent_by_its_speed_not_one_axis() {
        let diagonal = Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(80.0, 0.0, 80.0),
        };
        let falling = Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(0.0, -101.0, 0.0),
        };

        assert!(!diagonal.is_spent(), "113 m/s is above the minimum");
        assert!(!falling.is_spent(), "speed counts downward too");
    }

    #[test]
    fn a_fired_flight_has_the_muzzle_speed_along_a_non_unit_direction() {
        let origin = Vec3::new(5.0, 6.0, 7.0);

        let flight = Flight::fired(origin, Vec3::new(0.0, 3.0, 4.0), &rifle_round());

        assert_eq!(flight.position, origin);
        assert!(
            near(flight.velocity, Vec3::new(0.0, 0.6, 0.8) * 940.0, 1e-2),
            "{flight:?}"
        );
        assert!((flight.velocity.length() - 940.0).abs() < 1e-2);
    }

    #[test]
    fn gravity_scale_accepts_0_and_refuses_negative_and_non_finite() {
        let zero = GravityScale::new(0.0).expect("0 turns gravity off for rounds");
        let thirty = GravityScale::new(30.0).expect("30 is in range");

        assert_eq!(f32::from(zero), 0.0);
        assert_eq!(f32::from(thirty), 30.0);
        for bad in [-0.5, f32::NEG_INFINITY, f32::INFINITY, f32::NAN] {
            let result = GravityScale::new(bad);

            assert!(result.is_err(), "{bad}: {result:?}");
        }
    }

    #[test]
    fn gravity_scale_refuses_more_than_1000() {
        let top = GravityScale::new(MAX_GRAVITY_SCALE);
        let over = GravityScale::new(1000.01);

        assert_eq!(MAX_GRAVITY_SCALE, 1000.0);
        assert!(top.is_ok(), "1000 itself is allowed: {top:?}");
        assert!(over.is_err(), "{over:?}");
        assert!(over.unwrap_err().to_string().contains("1000"));
    }

    #[test]
    fn gravity_scale_defaults_to_1() {
        let scale = GravityScale::default();

        assert_eq!(f32::from(scale), 1.0);
        assert_eq!(scale, GravityScale::new(1.0).expect("1 is in range"));
    }

    #[test]
    fn a_gravity_scale_cannot_be_deserialised_around_its_validation() {
        let thirty: GravityScale = serde_json::from_str("30.0").expect("30 is in range");
        let zero: GravityScale = serde_json::from_str("0.0").expect("0 is in range");

        assert_eq!(thirty, GravityScale::new(30.0).expect("in range"));
        assert_eq!(zero, GravityScale::new(0.0).expect("in range"));
        for bad in ["-1.0", "1000.5", "2000.0"] {
            let result = serde_json::from_str::<GravityScale>(bad);

            assert!(result.is_err(), "{bad}: {result:?}");
        }
    }

    #[test]
    fn round_gravity_is_standard_gravity_times_the_scale() {
        let one = GravityScale::default();
        let thirty = GravityScale::new(30.0).expect("in range");

        assert_eq!(STANDARD_GRAVITY, 9.81);
        assert_eq!(one.gravity(), 9.81);
        assert_eq!(thirty.gravity(), 9.81_f32 * 30.0);
        assert_eq!(GravityScale::new(0.0).expect("in range").gravity(), 0.0);
    }

    #[test]
    fn flight_bounds_contain_their_points_grown_by_the_margin() {
        let bounds = FlightBounds::around(
            &[Vec3::new(10.0, 20.0, 30.0), Vec3::new(0.0, 0.0, 0.0)],
            5.0,
        );

        assert_eq!(bounds.min, Vec3::new(-5.0, -5.0, -5.0));
        assert_eq!(bounds.max, Vec3::new(15.0, 25.0, 35.0));
        assert!(bounds.contains(Vec3::new(5.0, 10.0, 15.0)));
        assert!(
            bounds.contains(Vec3::new(-5.0, -5.0, -5.0)),
            "a corner on a face is inside"
        );
        assert!(bounds.contains(Vec3::new(15.0, 25.0, 35.0)));
        assert!(bounds.contains(Vec3::new(15.0, 0.0, 0.0)), "on one face");
        for outside in [
            Vec3::new(-5.01, 0.0, 0.0),
            Vec3::new(15.01, 0.0, 0.0),
            Vec3::new(0.0, -5.01, 0.0),
            Vec3::new(0.0, 25.01, 0.0),
            Vec3::new(0.0, 0.0, -5.01),
            Vec3::new(0.0, 0.0, 35.01),
        ] {
            assert!(!bounds.contains(outside), "{outside:?}");
        }
    }

    #[test]
    fn flight_bounds_around_one_point_are_the_margin_cube() {
        let bounds = FlightBounds::around(&[Vec3::new(1.0, 2.0, 3.0)], 2.0);

        assert_eq!(bounds.min, Vec3::new(-1.0, 0.0, 1.0));
        assert_eq!(bounds.max, Vec3::new(3.0, 4.0, 5.0));
    }

    #[test]
    fn reach_is_the_box_diagonal() {
        let flat = FlightBounds::around(&[Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 0.0);
        let grown = FlightBounds::around(&[Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 1.0);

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
            speed in 100.0_f32..2000.0,
            drag in 0.0_f32..50.0,
            dt in 0.001_f32..0.1,
            x in -1.0_f32..1.0,
            y in -1.0_f32..1.0,
            z in 0.1_f32..1.0,
        ) {
            let ballistics = Ballistics { muzzle_velocity: speed, drag };
            let flight = Flight::fired(Vec3::ZERO, Vec3::new(x, y, z), &ballistics);

            let next = flight.step(&ballistics, 0.0, dt);

            prop_assert!(
                next.velocity.length() <= flight.velocity.length() * (1.0 + 1e-6),
                "{} -> {}",
                flight.velocity.length(),
                next.velocity.length()
            );
        }

        #[test]
        fn a_larger_gravity_scale_drops_a_round_further(
            low in 0.0_f32..500.0,
            extra in 1.0_f32..500.0,
            steps in 1_usize..8,
        ) {
            let ballistics = rifle_round();
            let fly = |scale: f32| {
                let gravity = GravityScale::new(scale).expect("in range").gravity();
                let mut flight = Flight::fired(Vec3::new(0.0, 10.0, 0.0), Vec3::Z, &ballistics);
                for _ in 0..steps {
                    flight = flight.step(&ballistics, gravity, DT);
                }
                flight.position.y
            };

            let gentle = fly(low);
            let heavy = fly(low + extra);

            prop_assert!(heavy < gentle, "{heavy} is not below {gentle}");
        }
    }
}

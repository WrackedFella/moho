//! Rounds in flight: a fixed-step integrator for position and velocity under gravity and
//! drag, the tester's gravity scale and the box a round may fly in.

use glam::Vec3;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Standard gravity, in m/s², positive down.
pub const STANDARD_GRAVITY: f32 = 9.81;

/// The largest gravity scale [`GravityScale::new`] accepts.
pub const MAX_GRAVITY_SCALE: f32 = 1000.0;

/// The speed, in m/s, at or below which a round is spent.
pub const MIN_SPEED: f32 = 100.0;

/// What a round's flight depends on, read from its definition.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ballistics {
    /// Speed leaving the muzzle, in m/s.
    pub muzzle_velocity: f32,
    /// Speed lost to the air, in 1/s.
    pub drag: f32,
}

/// A round in the air.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Flight {
    /// Where the round is, in metres.
    pub position: Vec3,
    /// How fast and which way it moves, in m/s.
    pub velocity: Vec3,
}

impl Flight {
    /// A round leaving `origin` along `direction`, which need not be normalised, at the muzzle
    /// velocity of `ballistics`.
    #[must_use]
    pub fn fired(origin: Vec3, direction: Vec3, ballistics: &Ballistics) -> Self {
        Self {
            position: origin,
            velocity: direction.normalize() * ballistics.muzzle_velocity,
        }
    }

    /// The round one step of `dt` seconds later, under `gravity` in m/s².
    ///
    /// The speed keeps `max(0, 1 - drag * dt)` of itself, then gravity pulls the vertical
    /// velocity down by `gravity * dt`; the position moves by the new velocity. Only plain
    /// multiplications, additions and subtractions are used, so every platform rounds alike.
    #[must_use]
    pub fn step(&self, ballistics: &Ballistics, gravity: f32, dt: f32) -> Flight {
        let kept = (1.0 - ballistics.drag * dt).max(0.0);
        let velocity = self.velocity * kept - Vec3::Y * gravity * dt;
        Flight {
            position: self.position + velocity * dt,
            velocity,
        }
    }

    /// Whether the round has slowed to [`MIN_SPEED`] or below.
    #[must_use]
    pub fn is_spent(&self) -> bool {
        self.velocity.length() <= MIN_SPEED
    }
}

/// Why a gravity scale was refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[error("a gravity scale is from 0 to {MAX_GRAVITY_SCALE}, got {value}")]
pub struct GravityScaleError {
    /// The value given.
    pub value: f32,
}

/// How many times standard gravity pulls a round; the tester's lever, not the world's.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f32")]
pub struct GravityScale(f32);

impl GravityScale {
    /// A scale of `value` times standard gravity.
    ///
    /// # Errors
    ///
    /// [`GravityScaleError`] when `value` is negative, not finite or above
    /// [`MAX_GRAVITY_SCALE`].
    pub fn new(value: f32) -> Result<Self, GravityScaleError> {
        if value.is_finite() && (0.0..=MAX_GRAVITY_SCALE).contains(&value) {
            Ok(Self(value))
        } else {
            Err(GravityScaleError { value })
        }
    }

    /// The acceleration this scale gives a round, in m/s².
    #[must_use]
    pub fn gravity(self) -> f32 {
        STANDARD_GRAVITY * self.0
    }
}

impl Default for GravityScale {
    /// Standard gravity; a derived default would be 0.
    fn default() -> Self {
        Self(1.0)
    }
}

impl TryFrom<f32> for GravityScale {
    type Error = GravityScaleError;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        Self::new(value)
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
    /// The smallest box holding every one of `points`, grown by `margin` metres on every side.
    /// With no points the box is empty and holds nothing.
    #[must_use]
    pub fn around(points: impl IntoIterator<Item = Vec3>, margin: f32) -> Self {
        let (min, max) = points.into_iter().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(min, max), point| (min.min(point), max.max(point)),
        );
        Self {
            min: min - Vec3::splat(margin),
            max: max + Vec3::splat(margin),
        }
    }

    /// Whether `point` is inside the box or on a face of it.
    #[must_use]
    pub fn contains(&self, point: Vec3) -> bool {
        self.min.cmple(point).all() && point.cmple(self.max).all()
    }

    /// The length of the box's diagonal, in metres: farther than any round can fly inside it.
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

    fn ball(muzzle_velocity: f32, drag: f32) -> Ballistics {
        Ballistics {
            muzzle_velocity,
            drag,
        }
    }

    fn scale(value: f32) -> GravityScale {
        GravityScale::new(value).expect("a valid gravity scale")
    }

    #[test]
    fn a_step_without_gravity_or_drag_moves_at_the_muzzle_velocity() {
        let ballistics = ball(940.0, 0.0);
        let flight = Flight::fired(Vec3::new(1.0, 1.6, -2.0), Vec3::Z, &ballistics);

        let next = flight.step(&ballistics, 0.0, DT);

        assert_eq!(flight.velocity, Vec3::new(0.0, 0.0, 940.0));
        assert_eq!(next.velocity, Vec3::new(0.0, 0.0, 940.0));
        assert_eq!(
            next.position,
            Vec3::new(1.0, 1.6, -2.0) + Vec3::new(0.0, 0.0, 940.0) * DT
        );
    }

    #[test]
    fn a_step_with_drag_takes_one_minus_drag_times_dt_of_the_speed() {
        let ballistics = ball(940.0, 1.0);
        let flight = Flight::fired(Vec3::ZERO, Vec3::Z, &ballistics);

        let next = flight.step(&ballistics, 0.0, DT);

        // 940 * 59 / 60: not the 940 * e^(-1/60) = 924.43 of an exponential decay.
        assert!(
            (next.velocity.z - 924.3333).abs() < 1e-3,
            "{}",
            next.velocity
        );
        assert_eq!(next.velocity.x, 0.0);
        assert_eq!(next.velocity.y, 0.0);
        assert_eq!(next.position, flight.position + next.velocity * DT);
    }

    #[test]
    fn gravity_changes_only_the_vertical_velocity() {
        let ballistics = ball(940.0, 0.0);
        let flight = Flight::fired(Vec3::ZERO, Vec3::new(1.0, 0.5, 2.0), &ballistics);

        let next = flight.step(&ballistics, STANDARD_GRAVITY, DT);

        assert_eq!(next.velocity.x, flight.velocity.x);
        assert_eq!(next.velocity.z, flight.velocity.z);
        assert_eq!(next.velocity.y, flight.velocity.y - STANDARD_GRAVITY * DT);
        assert_eq!(next.position, flight.position + next.velocity * DT);
    }

    #[test]
    fn drag_past_one_step_stops_the_round_and_never_reverses_it() {
        let ballistics = ball(940.0, 120.0);
        let flight = Flight::fired(Vec3::new(0.0, 1.6, 0.0), Vec3::Z, &ballistics);

        let stopped = flight.step(&ballistics, 0.0, DT);
        let falling = flight.step(&ballistics, STANDARD_GRAVITY, DT);

        assert_eq!(stopped.velocity, Vec3::ZERO);
        assert_eq!(stopped.position, flight.position);
        assert_eq!(falling.velocity.x, 0.0);
        assert_eq!(falling.velocity.z, 0.0);
        assert_eq!(falling.velocity.y, -(STANDARD_GRAVITY * DT));
    }

    proptest! {
        #[test]
        fn without_gravity_speed_never_grows(
            direction in (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0)
                .prop_filter("a direction", |(x, y, z)| x * x + y * y + z * z > 1e-3),
            muzzle_velocity in 101.0f32..2000.0,
            drag in 0.0f32..300.0,
            dt in 0.001f32..0.05,
        ) {
            let ballistics = ball(muzzle_velocity, drag);
            let flight = Flight::fired(
                Vec3::ZERO,
                Vec3::new(direction.0, direction.1, direction.2),
                &ballistics,
            );

            let next = flight.step(&ballistics, 0.0, dt);

            prop_assert!(next.velocity.length() <= flight.velocity.length());
        }

        #[test]
        fn a_larger_gravity_scale_drops_a_round_further(
            low in 0.0f32..500.0,
            extra in 1.0f32..500.0,
            steps in 1usize..30,
        ) {
            let ballistics = ball(940.0, 1.0);
            let height_after = |scale_value: f32| {
                let gravity = scale(scale_value).gravity();
                let mut flight = Flight::fired(Vec3::new(0.0, 1.6, 0.0), Vec3::Z, &ballistics);
                for _ in 0..steps {
                    flight = flight.step(&ballistics, gravity, DT);
                }
                flight.position.y
            };

            prop_assert!(height_after(low + extra) < height_after(low));
        }
    }

    #[test]
    fn a_flight_at_the_minimum_speed_is_spent() {
        let at = |speed: f32| Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(0.0, 0.0, speed),
        };

        assert!(at(MIN_SPEED).is_spent());
        assert!(at(MIN_SPEED - 1.0).is_spent());
        assert!(at(0.0).is_spent());
        assert!(!at(f32::next_up(MIN_SPEED)).is_spent());
        assert!(!at(940.0).is_spent());
        let diagonal = Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(60.0, 80.0, 0.0),
        };
        assert!(diagonal.is_spent(), "speed is the length, not one axis");
    }

    #[test]
    fn gravity_scale_accepts_0_and_refuses_negative_and_non_finite() {
        assert!(GravityScale::new(0.0).is_ok());
        assert!(GravityScale::new(1.0).is_ok());
        assert!(GravityScale::new(-0.5).is_err());
        assert!(GravityScale::new(f32::MIN).is_err());
        assert!(GravityScale::new(f32::NAN).is_err());
        assert!(GravityScale::new(f32::INFINITY).is_err());
        assert!(GravityScale::new(f32::NEG_INFINITY).is_err());
    }

    #[test]
    fn gravity_scale_defaults_to_1() {
        assert_eq!(GravityScale::default(), scale(1.0));
        assert_eq!(GravityScale::default().gravity(), STANDARD_GRAVITY);
    }

    #[test]
    fn gravity_scale_refuses_more_than_1000() {
        assert!(GravityScale::new(MAX_GRAVITY_SCALE).is_ok());
        assert!(GravityScale::new(f32::next_up(MAX_GRAVITY_SCALE)).is_err());
        assert!(GravityScale::new(1001.0).is_err());
        assert!(GravityScale::new(f32::MAX).is_err());
    }

    #[test]
    fn gravity_scale_deserialises_through_new_and_refuses_what_new_refuses() {
        let thirty: GravityScale = serde_json::from_str("30.0").expect("30 is a valid scale");
        let zero: GravityScale = serde_json::from_str("0.0").expect("0 is a valid scale");
        let negative = serde_json::from_str::<GravityScale>("-1.0");
        let over = serde_json::from_str::<GravityScale>("1001.0");

        assert_eq!(thirty, scale(30.0));
        assert_eq!(zero, scale(0.0));
        assert!(negative.is_err(), "{negative:?}");
        assert!(over.is_err(), "{over:?}");
        assert_eq!(
            serde_json::to_string(&scale(30.0)).expect("a scale serialises"),
            "30.0"
        );
    }

    #[test]
    fn round_gravity_is_standard_gravity_times_the_scale() {
        assert_eq!(scale(0.0).gravity(), 0.0);
        assert_eq!(scale(1.0).gravity(), 9.81);
        assert_eq!(scale(30.0).gravity(), 9.81_f32 * 30.0);
    }

    #[test]
    fn flight_bounds_contain_their_points_grown_by_the_margin() {
        let points = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 5.0, -20.0)];

        let bounds = FlightBounds::around(points, 100.0);

        assert_eq!(bounds.min, Vec3::new(-100.0, -100.0, -120.0));
        assert_eq!(bounds.max, Vec3::new(110.0, 105.0, 100.0));
        for point in points {
            assert!(bounds.contains(point), "{point}");
        }
        assert!(
            bounds.contains(Vec3::new(110.0, 0.0, 0.0)),
            "on the +x face"
        );
        assert!(
            bounds.contains(Vec3::new(0.0, -100.0, 0.0)),
            "on the -y face"
        );
        assert!(bounds.contains(bounds.min), "at the min corner");
        assert!(bounds.contains(bounds.max), "at the max corner");
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            let past_max = bounds.max + axis * 0.01;
            let past_min = bounds.min - axis * 0.01;
            assert!(!bounds.contains(past_max), "{past_max}");
            assert!(!bounds.contains(past_min), "{past_min}");
        }
    }

    #[test]
    fn reach_is_the_box_diagonal() {
        let flat = FlightBounds::around([Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 0.0);
        let grown = FlightBounds::around([Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 100.0);

        assert!((flat.reach() - 13.0).abs() < 1e-4, "{}", flat.reach());
        let expected = Vec3::new(203.0, 204.0, 212.0).length();
        assert!((grown.reach() - expected).abs() < 1e-3, "{}", grown.reach());
    }

    #[test]
    fn a_fired_flight_has_the_muzzle_speed_along_a_non_unit_direction() {
        let ballistics = ball(940.0, 1.0);
        let origin = Vec3::new(1.0, 2.0, 3.0);

        let along_z = Flight::fired(origin, Vec3::new(0.0, 0.0, 5.0), &ballistics);
        let slanted = Flight::fired(origin, Vec3::new(0.0, 3.0, 4.0), &ballistics);

        assert_eq!(along_z.position, origin);
        assert_eq!(along_z.velocity, Vec3::new(0.0, 0.0, 940.0));
        assert_eq!(slanted.position, origin);
        assert!((slanted.velocity.length() - 940.0).abs() < 1e-2);
        assert!(
            (slanted.velocity.y - 564.0).abs() < 1e-2,
            "{}",
            slanted.velocity
        );
        assert!(
            (slanted.velocity.z - 752.0).abs() < 1e-2,
            "{}",
            slanted.velocity
        );
    }
}

//! Round flight: a stepped point under gravity and drag, the gravity scale and the box a
//! flight is allowed to stay in. Platform-free; the cast that decides what a step hits is the
//! caller's.

use glam::Vec3;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Downward acceleration of a round at gravity scale 1, in m/s².
pub const STANDARD_GRAVITY: f32 = 9.81;

/// The largest gravity scale a tester can ask for.
pub const MAX_GRAVITY_SCALE: f32 = 1000.0;

/// A flight at or below this speed, in m/s, is spent.
pub const MIN_SPEED: f32 = 100.0;

/// How a round leaves the muzzle and slows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ballistics {
    /// Speed at the muzzle, in m/s.
    pub muzzle_velocity: f32,
    /// Fraction of the velocity lost per second, in 1/s.
    pub drag: f32,
}

/// A round in the air: where it is and how it moves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Flight {
    /// Where the round is, in metres.
    pub position: Vec3,
    /// Its velocity, in m/s.
    pub velocity: Vec3,
}

impl Flight {
    /// A round leaving `origin` along `direction` (need not be normalised) at the muzzle
    /// velocity of `ballistics`.
    pub fn fired(origin: Vec3, direction: Vec3, ballistics: &Ballistics) -> Self {
        Self {
            position: origin,
            velocity: direction.normalize_or_zero() * ballistics.muzzle_velocity,
        }
    }

    /// The flight `dt` seconds on, under `gravity` m/s² downward.
    ///
    /// Drag takes a fraction of the velocity per second but never reverses it, and only
    /// correctly rounded IEEE operations are used, so a replay is exact on one platform.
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
        self.velocity.length_squared() <= MIN_SPEED * MIN_SPEED
    }
}

/// Why a gravity scale was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum GravityScaleError {
    /// A scale below 0.
    #[error("the gravity scale must not be negative")]
    Negative,
    /// NaN or infinite.
    #[error("the gravity scale must be a finite number")]
    NotFinite,
    /// Above [`MAX_GRAVITY_SCALE`].
    #[error("the gravity scale must not be above {MAX_GRAVITY_SCALE}")]
    TooLarge,
}

/// How many times standard gravity pulls rounds; 1 by default, 0 for none.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f32", into = "f32")]
pub struct GravityScale(f32);

impl Default for GravityScale {
    fn default() -> Self {
        Self(1.0)
    }
}

impl GravityScale {
    /// A scale of `scale`.
    ///
    /// # Errors
    ///
    /// [`GravityScaleError`] for a negative, non-finite or too large `scale`.
    pub fn new(scale: f32) -> Result<Self, GravityScaleError> {
        if !scale.is_finite() {
            Err(GravityScaleError::NotFinite)
        } else if scale < 0.0 {
            Err(GravityScaleError::Negative)
        } else if scale > MAX_GRAVITY_SCALE {
            Err(GravityScaleError::TooLarge)
        } else {
            Ok(Self(scale))
        }
    }

    /// The downward acceleration this scale gives a round, in m/s².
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

impl From<GravityScale> for f32 {
    fn from(scale: GravityScale) -> Self {
        scale.0
    }
}

/// The box a flight may stay in; a round that leaves it is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FlightBounds {
    /// The corner with the smallest coordinates.
    pub min: Vec3,
    /// The corner with the largest coordinates.
    pub max: Vec3,
}

impl FlightBounds {
    /// The smallest box holding every one of `points`, grown by `margin` metres on every side.
    ///
    /// With no points the box is the origin grown by `margin`.
    pub fn around(points: impl IntoIterator<Item = Vec3>, margin: f32) -> Self {
        let mut points = points.into_iter();
        let first = points.next().unwrap_or(Vec3::ZERO);
        let (min, max) = points.fold((first, first), |(min, max), point| {
            (min.min(point), max.max(point))
        });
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

    /// The length of the box's diagonal, in metres: a ray this long crosses the whole box.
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
        GravityScale::new(value).expect("the test scale is valid")
    }

    #[test]
    fn a_step_without_gravity_or_drag_moves_at_the_muzzle_velocity() {
        let ballistics = ball(940.0, 0.0);
        let flight = Flight::fired(Vec3::new(1.0, 2.0, 3.0), Vec3::Z, &ballistics);

        let next = flight.step(&ballistics, 0.0, DT);

        assert_eq!(next.velocity, Vec3::new(0.0, 0.0, 940.0));
        let moved = next.position - Vec3::new(1.0, 2.0, 3.0);
        assert!(
            (moved - Vec3::new(0.0, 0.0, 940.0 * DT)).length() < 1e-3,
            "{moved:?}"
        );
    }

    #[test]
    fn gravity_changes_only_the_vertical_velocity() {
        let ballistics = ball(940.0, 0.0);
        let flight = Flight::fired(Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0), &ballistics);

        let next = flight.step(&ballistics, STANDARD_GRAVITY, 0.1);

        assert_eq!(next.velocity.x, flight.velocity.x);
        assert_eq!(next.velocity.z, flight.velocity.z);
        assert!(
            (next.velocity.y + STANDARD_GRAVITY * 0.1).abs() < 1e-5,
            "{:?}",
            next.velocity
        );
        assert!(
            (next.position.y - next.velocity.y * 0.1).abs() < 1e-5,
            "the step moves by the new velocity: {:?}",
            next.position
        );
    }

    #[test]
    fn drag_past_one_step_stops_the_round_and_never_reverses_it() {
        let ballistics = ball(940.0, 100.0);
        let flight = Flight::fired(Vec3::new(0.0, 5.0, 0.0), Vec3::Z, &ballistics);

        let stopped = flight.step(&ballistics, 0.0, DT);
        let still = stopped.step(&ballistics, 0.0, DT);
        let falling = flight.step(&ballistics, STANDARD_GRAVITY, DT);

        assert_eq!(stopped.velocity, Vec3::ZERO);
        assert_eq!(stopped.position, Vec3::new(0.0, 5.0, 0.0));
        assert_eq!(still, stopped);
        assert_eq!(falling.velocity.z, 0.0);
        assert!(falling.velocity.y < 0.0, "{:?}", falling.velocity);
    }

    #[test]
    fn drag_slows_the_round_by_the_fraction_per_second() {
        let ballistics = ball(1000.0, 6.0);
        let flight = Flight::fired(Vec3::ZERO, Vec3::Z, &ballistics);

        let next = flight.step(&ballistics, 0.0, 0.05);

        assert!(
            (next.velocity.z - 700.0).abs() < 1e-2,
            "{:?}",
            next.velocity
        );
    }

    #[test]
    fn a_flight_at_the_minimum_speed_is_spent() {
        let flight_at = |speed: f32| Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(0.0, 0.0, speed),
        };

        assert!(flight_at(0.0).is_spent());
        assert!(flight_at(MIN_SPEED - 0.01).is_spent());
        assert!(flight_at(MIN_SPEED).is_spent());
        assert!(!flight_at(MIN_SPEED + 0.01).is_spent());
        assert!(!flight_at(940.0).is_spent());
    }

    #[test]
    fn a_fired_flight_has_the_muzzle_speed_along_a_non_unit_direction() {
        let ballistics = ball(940.0, 1.0);
        let origin = Vec3::new(4.0, 1.6, -2.0);

        let flight = Flight::fired(origin, Vec3::new(0.0, 3.0, 4.0), &ballistics);

        assert_eq!(flight.position, origin);
        assert!(
            (flight.velocity.length() - 940.0).abs() < 1e-2,
            "{flight:?}"
        );
        assert!(
            (flight.velocity - Vec3::new(0.0, 0.6, 0.8) * 940.0).length() < 1e-2,
            "{flight:?}"
        );
    }

    #[test]
    fn gravity_scale_accepts_0_and_refuses_negative_and_non_finite() {
        assert_eq!(scale(0.0).gravity(), 0.0);
        assert_eq!(scale(30.0).gravity(), STANDARD_GRAVITY * 30.0);
        assert_eq!(GravityScale::new(-0.5), Err(GravityScaleError::Negative));
        assert!(GravityScale::new(f32::NEG_INFINITY).is_err());
        assert_eq!(
            GravityScale::new(f32::NAN),
            Err(GravityScaleError::NotFinite)
        );
        assert_eq!(
            GravityScale::new(f32::INFINITY),
            Err(GravityScaleError::NotFinite)
        );
    }

    #[test]
    fn gravity_scale_refuses_more_than_1000() {
        assert!(GravityScale::new(MAX_GRAVITY_SCALE).is_ok());
        assert_eq!(
            GravityScale::new(MAX_GRAVITY_SCALE + 0.1),
            Err(GravityScaleError::TooLarge)
        );
        assert_eq!(GravityScale::new(1e9), Err(GravityScaleError::TooLarge));
    }

    #[test]
    fn gravity_scale_defaults_to_1() {
        assert_eq!(GravityScale::default(), scale(1.0));
        assert_eq!(GravityScale::default().gravity(), STANDARD_GRAVITY);
    }

    #[test]
    fn round_gravity_is_standard_gravity_times_the_scale() {
        assert_eq!(scale(1.0).gravity(), STANDARD_GRAVITY);
        assert_eq!(scale(30.0).gravity(), STANDARD_GRAVITY * 30.0);
        assert_eq!(scale(0.0).gravity(), 0.0);
        assert_eq!(STANDARD_GRAVITY, 9.81);
    }

    #[test]
    fn flight_bounds_contain_their_points_grown_by_the_margin() {
        // Each axis' extremes come from different points.
        let points = [
            Vec3::new(2.0, 7.0, -3.0),
            Vec3::new(5.0, 1.0, 4.0),
            Vec3::new(-1.0, 3.0, 2.0),
        ];

        let bounds = FlightBounds::around(points, 1.0);

        assert_eq!(bounds.min, Vec3::new(-2.0, 0.0, -4.0));
        assert_eq!(bounds.max, Vec3::new(6.0, 8.0, 5.0));
        for point in points {
            assert!(bounds.contains(point), "{point:?}");
        }
        assert!(bounds.contains(Vec3::new(-2.0, 0.0, -4.0)), "a corner");
        assert!(bounds.contains(Vec3::new(6.0, 8.0, 5.0)), "the far corner");
        assert!(
            bounds.contains(Vec3::new(6.0, 4.0, 0.0)),
            "a point on a face"
        );
        assert!(bounds.contains(Vec3::new(2.0, 4.0, 0.0)));
    }

    #[test]
    fn flight_bounds_exclude_a_point_just_past_any_face() {
        let bounds = FlightBounds::around([Vec3::ZERO, Vec3::new(10.0, 5.0, 2.0)], 1.0);
        let past = [
            Vec3::new(-1.01, 0.0, 0.0),
            Vec3::new(11.01, 0.0, 0.0),
            Vec3::new(0.0, -1.01, 0.0),
            Vec3::new(0.0, 6.01, 0.0),
            Vec3::new(0.0, 0.0, -1.01),
            Vec3::new(0.0, 0.0, 3.01),
        ];

        for point in past {
            assert!(!bounds.contains(point), "{point:?}");
        }
    }

    #[test]
    fn reach_is_the_box_diagonal() {
        let exact = FlightBounds::around([Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 0.0);
        let grown = FlightBounds::around([Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 1.0);

        assert!((exact.reach() - 13.0).abs() < 1e-4, "{}", exact.reach());
        assert!(
            (grown.reach() - 257.0_f32.sqrt()).abs() < 1e-4,
            "{}",
            grown.reach()
        );
    }

    #[test]
    fn a_gravity_scale_converts_to_and_from_its_number() {
        assert_eq!(f32::from(scale(30.0)), 30.0);
        assert_eq!(f32::from(scale(0.0)), 0.0);
        assert_eq!(GravityScale::try_from(30.0), Ok(scale(30.0)));
        assert_eq!(
            GravityScale::try_from(-1.0),
            Err(GravityScaleError::Negative)
        );
        assert_eq!(
            GravityScale::try_from(2000.0),
            Err(GravityScaleError::TooLarge)
        );
    }

    #[test]
    fn a_gravity_scale_round_trips_through_serde_and_refuses_bad_values() {
        let json = serde_json::to_string(&scale(30.0)).expect("a scale serialises");
        let back: GravityScale = serde_json::from_str(&json).expect("it reads back");

        assert_eq!(json, "30.0");
        assert_eq!(back, scale(30.0));
        assert_eq!(
            serde_json::from_str::<GravityScale>("0.0").expect("0 is valid"),
            scale(0.0)
        );
        assert!(serde_json::from_str::<GravityScale>("-1.0").is_err());
        assert!(serde_json::from_str::<GravityScale>("2000.0").is_err());
    }

    proptest! {
        #[test]
        fn without_gravity_speed_never_grows(
            muzzle in 200.0f32..1500.0,
            drag in 0.0f32..200.0,
            dt in 0.001f32..0.05,
            direction in (0.1f32..1.0, -1.0f32..1.0, -1.0f32..1.0),
            steps in 1usize..30,
        ) {
            let ballistics = ball(muzzle, drag);
            let mut flight =
                Flight::fired(Vec3::ZERO, Vec3::new(direction.0, direction.1, direction.2), &ballistics);

            prop_assert!(
                (flight.velocity.length() - muzzle).abs() <= muzzle * 1e-4,
                "fired at {}, not {}", flight.velocity.length(), muzzle
            );
            for _ in 0..steps {
                let before = flight.velocity.length();
                flight = flight.step(&ballistics, 0.0, dt);
                prop_assert!(
                    flight.velocity.length() <= before * (1.0 + 1e-6),
                    "{} grew to {}", before, flight.velocity.length()
                );
            }
        }

        #[test]
        fn a_larger_gravity_scale_drops_a_round_further(
            low in 0.0f32..500.0,
            extra in 0.5f32..500.0,
            dt in 0.005f32..0.05,
            steps in 1usize..20,
        ) {
            let ballistics = ball(940.0, 1.0);
            let fly = |scale_value: f32| {
                let gravity = scale(scale_value).gravity();
                let mut flight = Flight::fired(Vec3::ZERO, Vec3::Z, &ballistics);
                for _ in 0..steps {
                    flight = flight.step(&ballistics, gravity, dt);
                }
                flight.position.y
            };

            let lighter = fly(low);
            let heavier = fly(low + extra);

            prop_assert!(heavier < lighter, "{} vs {}", heavier, lighter);
        }
    }
}

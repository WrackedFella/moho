//! A round in flight: muzzle velocity, drag and gravity stepped as a point mass, and the box a
//! round may fly in.

use glam::Vec3;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::item::RoundSpec;

/// Acceleration of gravity in m/s², the unit a [`GravityScale`] multiplies.
pub const STANDARD_GRAVITY: f32 = 9.81;

/// The largest gravity scale [`GravityScale::new`] accepts.
pub const MAX_GRAVITY_SCALE: f32 = 1000.0;

/// A flight at or below this speed in m/s is spent.
pub const MIN_SPEED: f32 = 100.0;

/// What a round carries: muzzle velocity in m/s and drag in 1/s.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ballistics {
    /// Speed leaving the muzzle, in m/s.
    pub muzzle_velocity: f32,
    /// Fraction of its velocity a round loses per second, in 1/s.
    pub drag: f32,
}

impl From<&RoundSpec> for Ballistics {
    fn from(spec: &RoundSpec) -> Self {
        Self {
            muzzle_velocity: spec.muzzle_velocity,
            drag: spec.drag,
        }
    }
}

/// Where a round is and where it is going.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Flight {
    /// Metres, in world axes.
    pub position: Vec3,
    /// Metres per second, in world axes.
    pub velocity: Vec3,
}

impl Flight {
    /// A round leaving `origin` along `direction` (need not be normalised) at the muzzle
    /// velocity of `ballistics`.
    #[must_use]
    pub fn fired(origin: Vec3, direction: Vec3, ballistics: &Ballistics) -> Self {
        Self {
            position: origin,
            velocity: direction.normalize_or_zero() * ballistics.muzzle_velocity,
        }
    }

    /// The flight one `dt` later under `gravity` m/s² downward and the drag of `ballistics`.
    #[must_use]
    pub fn step(&self, ballistics: &Ballistics, gravity: f32, dt: f32) -> Self {
        // Only correctly rounded IEEE operations, so one platform replays exactly.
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
        self.velocity.length() <= MIN_SPEED
    }
}

/// Why a [`GravityScale`] was refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[non_exhaustive]
pub enum GravityScaleError {
    /// NaN or infinite.
    #[error("gravity scale {value} is not finite")]
    NotFinite {
        /// The value given.
        value: f32,
    },
    /// Below 0.
    #[error("gravity scale {value} is negative")]
    Negative {
        /// The value given.
        value: f32,
    },
    /// Above [`MAX_GRAVITY_SCALE`].
    #[error("gravity scale {value} is above 1000")]
    TooLarge {
        /// The value given.
        value: f32,
    },
}

/// How many times standard gravity pulls on rounds; the world's gravity is unaffected.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f32")]
pub struct GravityScale(f32);

impl GravityScale {
    /// A scale of `value`.
    ///
    /// # Errors
    ///
    /// [`GravityScaleError`] when `value` is negative, not finite or above
    /// [`MAX_GRAVITY_SCALE`].
    pub fn new(value: f32) -> Result<Self, GravityScaleError> {
        if !value.is_finite() {
            Err(GravityScaleError::NotFinite { value })
        } else if value < 0.0 {
            Err(GravityScaleError::Negative { value })
        } else if value > MAX_GRAVITY_SCALE {
            Err(GravityScaleError::TooLarge { value })
        } else {
            Ok(Self(value))
        }
    }

    /// The downward acceleration of rounds in m/s²: [`STANDARD_GRAVITY`] times the scale.
    #[must_use]
    pub fn gravity(self) -> f32 {
        STANDARD_GRAVITY * self.0
    }
}

impl Default for GravityScale {
    /// Scale 1: rounds fall as standard gravity pulls them.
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
    /// The box around `points`, grown by `margin` metres on every side.
    #[must_use]
    pub fn around(points: &[Vec3], margin: f32) -> Self {
        let (min, max) = points
            .iter()
            .fold(None, |bounds: Option<(Vec3, Vec3)>, &point| {
                Some(bounds.map_or((point, point), |(min, max)| {
                    (min.min(point), max.max(point))
                }))
            })
            .unwrap_or((Vec3::ZERO, Vec3::ZERO));
        Self {
            min: min - Vec3::splat(margin),
            max: max + Vec3::splat(margin),
        }
    }

    /// Whether `point` is inside the box or on its surface.
    #[must_use]
    pub fn contains(&self, point: Vec3) -> bool {
        point.cmpge(self.min).all() && point.cmple(self.max).all()
    }

    /// The length of the box's diagonal: the farthest a ray inside it can need to reach.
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

    fn approx(actual: Vec3, expected: Vec3, tolerance: f32) {
        assert!(
            actual.distance(expected) <= tolerance,
            "expected {expected:?}, got {actual:?}"
        );
    }

    fn flying(velocity: Vec3) -> Flight {
        Flight {
            position: Vec3::new(1.0, 2.0, 3.0),
            velocity,
        }
    }

    fn scale(value: f32) -> GravityScale {
        GravityScale::new(value).expect("the test scale is valid")
    }

    #[test]
    fn a_step_without_gravity_or_drag_moves_at_the_muzzle_velocity() {
        let ballistics = Ballistics {
            muzzle_velocity: 940.0,
            drag: 0.0,
        };
        let origin = Vec3::new(1.0, 2.0, 3.0);
        let fired = Flight::fired(origin, Vec3::Z, &ballistics);

        let stepped = fired.step(&ballistics, 0.0, DT);

        assert_eq!(stepped.velocity, Vec3::new(0.0, 0.0, 940.0));
        approx(stepped.position, origin + Vec3::Z * (940.0 * DT), 1e-3);
    }

    #[test]
    fn a_step_follows_drag_then_gravity_then_moves_on_the_new_velocity() {
        let ballistics = Ballistics {
            muzzle_velocity: 100.0,
            drag: 1.0,
        };
        let before = Flight {
            position: Vec3::ZERO,
            velocity: Vec3::new(3.0, 0.0, 100.0),
        };

        let after = before.step(&ballistics, 10.0, 0.1);

        // Drag scales every component; gravity then changes only the vertical one.
        approx(after.velocity, Vec3::new(2.7, -1.0, 90.0), 1e-4);
        approx(after.position, Vec3::new(0.27, -0.1, 9.0), 1e-4);
    }

    #[test]
    fn drag_past_one_step_stops_the_round_and_never_reverses_it() {
        let ballistics = Ballistics {
            muzzle_velocity: 500.0,
            drag: 100.0,
        };
        let before = flying(Vec3::new(0.0, 0.0, 500.0));

        let after = before.step(&ballistics, 0.0, 0.05);

        assert_eq!(after.velocity, Vec3::ZERO);
        assert_eq!(after.position, before.position);
    }

    proptest! {
        #[test]
        fn without_gravity_speed_never_grows(
            velocity in prop::array::uniform3(-2000.0_f32..2000.0),
            drag in 0.0_f32..200.0,
            dt in 0.001_f32..0.1,
        ) {
            let ballistics = Ballistics { muzzle_velocity: 940.0, drag };
            let before = flying(Vec3::from_array(velocity));

            let after = before.step(&ballistics, 0.0, dt);

            prop_assert!(
                after.velocity.length() <= before.velocity.length() * (1.0 + 1e-6),
                "{before:?} -> {after:?}"
            );
        }

        #[test]
        fn a_larger_gravity_scale_drops_a_round_further(
            low in 0.0_f32..500.0,
            extra in 0.5_f32..500.0,
            steps in 1usize..20,
        ) {
            let ballistics = Ballistics { muzzle_velocity: 940.0, drag: 1.0 };
            let fly = |scale_value: f32| {
                let gravity = scale(scale_value).gravity();
                let mut flight = Flight::fired(Vec3::new(0.0, 1.6, 0.0), Vec3::Z, &ballistics);
                for _ in 0..steps {
                    flight = flight.step(&ballistics, gravity, DT);
                }
                flight.position.y
            };

            let lighter = fly(low);
            let heavier = fly(low + extra);

            prop_assert!(heavier < lighter, "{heavier} !< {lighter}");
        }
    }

    #[test]
    fn a_flight_at_the_minimum_speed_is_spent() {
        let at = flying(Vec3::new(0.0, 0.0, MIN_SPEED));
        let below = flying(Vec3::new(0.0, 0.0, MIN_SPEED - 0.01));
        let above = flying(Vec3::new(0.0, 0.0, MIN_SPEED + 0.01));
        let still = flying(Vec3::ZERO);

        assert!(at.is_spent());
        assert!(below.is_spent());
        assert!(still.is_spent());
        assert!(!above.is_spent());
    }

    #[test]
    fn a_flight_is_spent_by_its_speed_not_its_direction() {
        let down = flying(Vec3::new(0.0, -MIN_SPEED - 1.0, 0.0));
        let slow_diagonal = flying(Vec3::new(50.0, 50.0, 50.0));
        let fast_diagonal = flying(Vec3::new(70.0, 70.0, 70.0));

        assert!(!down.is_spent());
        assert!(slow_diagonal.is_spent(), "86.6 m/s is below the minimum");
        assert!(!fast_diagonal.is_spent(), "121 m/s is above the minimum");
    }

    #[test]
    fn gravity_scale_accepts_0_and_refuses_negative_and_non_finite() {
        assert!(GravityScale::new(0.0).is_ok());
        assert!(GravityScale::new(1.0).is_ok());
        assert!(GravityScale::new(30.0).is_ok());
        for refused in [-0.001, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let result = GravityScale::new(refused);

            assert!(result.is_err(), "{refused} was accepted: {result:?}");
        }
    }

    #[test]
    fn gravity_scale_refuses_more_than_1000() {
        let just_over = f32::from_bits(MAX_GRAVITY_SCALE.to_bits() + 1);

        let at_the_limit = GravityScale::new(MAX_GRAVITY_SCALE);
        let over = GravityScale::new(just_over);

        assert!(at_the_limit.is_ok(), "{at_the_limit:?}");
        assert!(over.is_err(), "{over:?}");
        assert!(GravityScale::new(5000.0).is_err());
    }

    #[test]
    fn gravity_scale_defaults_to_1() {
        let default = GravityScale::default();

        assert_eq!(default, scale(1.0));
        assert_eq!(default.gravity(), STANDARD_GRAVITY);
    }

    #[test]
    fn gravity_scale_deserialises_through_the_same_checks_as_new() {
        let valid: GravityScale = serde_json::from_value(json!(30.0)).expect("30 is valid");
        let negative = serde_json::from_value::<GravityScale>(json!(-1.0));
        let too_large = serde_json::from_value::<GravityScale>(json!(1000.5));

        assert_eq!(valid, scale(30.0));
        assert!(negative.is_err(), "{negative:?}");
        assert!(too_large.is_err(), "{too_large:?}");
    }

    #[test]
    fn round_gravity_is_standard_gravity_times_the_scale() {
        assert_eq!(STANDARD_GRAVITY, 9.81);

        assert_eq!(scale(0.0).gravity(), 0.0);
        assert_eq!(scale(1.0).gravity(), 9.81);
        assert_eq!(scale(30.0).gravity(), 9.81 * 30.0);
    }

    #[test]
    fn flight_bounds_contain_their_points_grown_by_the_margin() {
        let points = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 5.0, -4.0)];

        let bounds = FlightBounds::around(&points, 2.0);

        assert_eq!(bounds.min, Vec3::new(-2.0, -2.0, -6.0));
        assert_eq!(bounds.max, Vec3::new(12.0, 7.0, 2.0));
        for point in points {
            assert!(bounds.contains(point), "{point:?}");
        }
        assert!(bounds.contains(Vec3::new(12.0, 7.0, 2.0)), "a corner");
        assert!(bounds.contains(Vec3::new(12.0, 0.0, 0.0)), "on the +x face");
        assert!(bounds.contains(Vec3::new(-2.0, 0.0, -6.0)), "on an edge");
        assert!(!bounds.contains(Vec3::new(12.01, 0.0, 0.0)));
        assert!(!bounds.contains(Vec3::new(-2.01, 0.0, 0.0)));
        assert!(!bounds.contains(Vec3::new(0.0, 7.01, 0.0)));
        assert!(!bounds.contains(Vec3::new(0.0, -2.01, 0.0)));
        assert!(!bounds.contains(Vec3::new(0.0, 0.0, 2.01)));
        assert!(!bounds.contains(Vec3::new(0.0, 0.0, -6.01)));
    }

    #[test]
    fn reach_is_the_box_diagonal() {
        let bounds = FlightBounds::around(&[Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 0.0);
        let grown = FlightBounds::around(&[Vec3::ZERO, Vec3::new(3.0, 4.0, 12.0)], 1.0);

        assert!((bounds.reach() - 13.0).abs() < 1e-4, "{}", bounds.reach());
        let expected = (5.0_f32 * 5.0 + 6.0 * 6.0 + 14.0 * 14.0).sqrt();
        assert!((grown.reach() - expected).abs() < 1e-4, "{}", grown.reach());
    }

    #[test]
    fn a_fired_flight_has_the_muzzle_speed_along_a_non_unit_direction() {
        let ballistics = Ballistics {
            muzzle_velocity: 940.0,
            drag: 1.0,
        };
        let origin = Vec3::new(1.0, 2.0, 3.0);

        let flight = Flight::fired(origin, Vec3::new(0.0, 30.0, 40.0), &ballistics);

        assert_eq!(flight.position, origin);
        approx(flight.velocity, Vec3::new(0.0, 564.0, 752.0), 1e-2);
        assert!((flight.velocity.length() - 940.0).abs() < 1e-2);
    }
}

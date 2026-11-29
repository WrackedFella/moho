//! Where the player's rounds leave the weapon, and the point they are aimed at.

use glam::Vec3;
use serde::Deserialize;
use thiserror::Error;

/// Why a muzzle offset was refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[non_exhaustive]
pub enum MuzzleError {
    /// A distance that is not finite or lies outside `[0, 1.5]` metres.
    #[error("muzzle {field} must be finite and within 0 to 1.5 m, got {value}")]
    OutOfRange {
        /// The field's name in a definition file.
        field: &'static str,
        /// What it was given.
        value: f32,
    },
    /// A muzzle level with the eye or behind it.
    #[error("muzzle forward must be above 0, got {value}")]
    NotAhead {
        /// What `forward` was given.
        value: f32,
    },
}

/// The farthest the muzzle may sit from the eye along any one axis, in metres.
const MAX_DISTANCE: f32 = 1.5;

/// Where a weapon's muzzle sits from the eye, in the view frame, in metres.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "RawMuzzle")]
pub struct MuzzleOffset {
    side: f32,
    down: f32,
    forward: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMuzzle {
    side: f32,
    down: f32,
    forward: f32,
}

impl TryFrom<RawMuzzle> for MuzzleOffset {
    type Error = MuzzleError;

    fn try_from(raw: RawMuzzle) -> Result<Self, Self::Error> {
        Self::new(raw.side, raw.down, raw.forward)
    }
}

impl MuzzleOffset {
    /// An offset of `side` toward the shooting hand, `down` below the eye and `forward` ahead of it.
    ///
    /// # Errors
    /// [`MuzzleError`] naming the first field that is not finite or not in `[0, 1.5]`, or
    /// `forward` when it is zero.
    pub fn new(side: f32, down: f32, forward: f32) -> Result<Self, MuzzleError> {
        for (field, value) in [("side", side), ("down", down), ("forward", forward)] {
            if !(0.0..=MAX_DISTANCE).contains(&value) {
                return Err(MuzzleError::OutOfRange { field, value });
            }
        }
        if forward == 0.0 {
            return Err(MuzzleError::NotAhead { value: forward });
        }
        Ok(Self {
            side,
            down,
            forward,
        })
    }

    /// Metres toward the shooting hand.
    #[must_use]
    pub fn side(self) -> f32 {
        self.side
    }

    /// Metres below the eye.
    #[must_use]
    pub fn down(self) -> f32 {
        self.down
    }

    /// Metres ahead of the eye.
    #[must_use]
    pub fn forward(self) -> f32 {
        self.forward
    }

    /// The muzzle for an eye at `eye` whose view has the unit axes `right`, `up` and `forward`:
    /// `eye + right * side - up * down + forward * forward`.
    #[must_use]
    pub fn place(self, eye: Vec3, right: Vec3, up: Vec3, forward: Vec3) -> Vec3 {
        eye + right * self.side - up * self.down + forward * self.forward
    }
}

/// How far the crosshair ray's first hit may be, and where rounds aim when it hits nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Convergence {
    /// The nearest aim point along the crosshair ray, in metres.
    pub min: f32,
    /// The aim point's distance when the crosshair ray hits nothing, in metres.
    pub fallback: f32,
}

/// The point a round is aimed at: along the crosshair ray from `eye` along `forward`, at the first
/// hit's distance `hit` but never nearer than `convergence.min`, else at `convergence.fallback`.
#[must_use]
pub fn aim_point(eye: Vec3, forward: Vec3, hit: Option<f32>, convergence: Convergence) -> Vec3 {
    let distance = hit.map_or(convergence.fallback, |hit| hit.max(convergence.min));
    eye + forward * distance
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    const CONVERGENCE: Convergence = Convergence {
        min: 1.0,
        fallback: 100.0,
    };

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-4
    }

    #[test]
    fn a_hit_nearer_than_the_floor_aims_at_the_floor() {
        let eye = Vec3::new(1.0, 1.6, 2.0);

        let aim = aim_point(eye, Vec3::Z, Some(0.2), CONVERGENCE);

        assert!(close(aim, eye + Vec3::Z * 1.0), "{aim:?}");
    }

    #[test]
    fn a_hit_beyond_the_floor_aims_at_the_hit() {
        let eye = Vec3::new(1.0, 1.6, 2.0);

        let aim = aim_point(eye, Vec3::X, Some(37.5), CONVERGENCE);

        assert!(close(aim, eye + Vec3::X * 37.5), "{aim:?}");
    }

    #[test]
    fn no_hit_aims_at_the_fallback_distance_along_the_crosshair_ray() {
        let eye = Vec3::new(0.0, 1.6, 0.0);
        let forward = Vec3::new(0.6, 0.0, 0.8);

        let aim = aim_point(eye, forward, None, CONVERGENCE);

        assert!(close(aim, eye + forward * 100.0), "{aim:?}");
    }

    #[test]
    fn a_hit_farther_than_the_fallback_still_aims_at_the_hit() {
        let aim = aim_point(Vec3::ZERO, Vec3::Z, Some(250.0), CONVERGENCE);

        assert!(close(aim, Vec3::Z * 250.0), "{aim:?}");
    }

    #[test]
    fn place_moves_the_eye_right_down_and_forward_in_the_view_frame() {
        let offset = MuzzleOffset::new(0.10, 0.29, 0.87).expect("a valid offset");
        let eye = Vec3::new(1.0, 1.63, 2.0);

        let muzzle = offset.place(eye, -Vec3::X, Vec3::Y, Vec3::Z);

        assert!(
            close(muzzle, Vec3::new(0.9, 1.34, 2.87)),
            "right is -X when facing +Z: {muzzle:?}"
        );
    }

    #[test]
    fn place_follows_a_turned_view() {
        let offset = MuzzleOffset::new(0.2, 0.1, 0.5).expect("a valid offset");

        let muzzle = offset.place(Vec3::ZERO, Vec3::Z, Vec3::Y, Vec3::X);

        assert!(close(muzzle, Vec3::new(0.5, -0.1, 0.2)), "{muzzle:?}");
    }

    #[test]
    fn an_offset_in_range_keeps_its_three_distances() {
        let offset = MuzzleOffset::new(0.0, 1.5, 0.01).expect("the bounds are allowed");

        assert_eq!(
            (offset.side(), offset.down(), offset.forward()),
            (0.0, 1.5, 0.01)
        );
    }

    #[test]
    fn an_offset_reads_back_each_distance_it_was_given_as_a_distinct_value() {
        let offset = MuzzleOffset::new(0.15, 0.12, 0.6).expect("a valid offset");

        assert_eq!(offset.side(), 0.15);
        assert_eq!(offset.down(), 0.12);
        assert_eq!(offset.forward(), 0.6);
    }

    #[test]
    fn an_offset_out_of_range_or_not_finite_is_refused_naming_the_field() {
        let bad = [-0.01, 1.51, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        for value in bad {
            let cases = [
                ("side", MuzzleOffset::new(value, 0.2, 0.5)),
                ("down", MuzzleOffset::new(0.1, value, 0.5)),
                ("forward", MuzzleOffset::new(0.1, 0.2, value)),
            ];
            for (field, result) in cases {
                let error = result.expect_err("an out-of-range distance is refused");

                let names_the_field = match error {
                    MuzzleError::OutOfRange { field: named, .. } => named == field,
                    MuzzleError::NotAhead { .. } => field == "forward",
                };
                assert!(names_the_field, "{field} = {value}: {error:?}");
                assert!(
                    error.to_string().contains(field),
                    "{field} = {value}: {error}"
                );
            }
        }
    }

    #[test]
    fn a_zero_forward_is_refused() {
        let error = MuzzleOffset::new(0.1, 0.2, 0.0).expect_err("a muzzle level with the eye");

        assert_eq!(error, MuzzleError::NotAhead { value: 0.0 });
        assert!(error.to_string().contains("forward"), "{error}");
    }

    #[test]
    fn a_muzzle_naming_a_misspelt_field_is_refused() {
        let error = serde_json::from_value::<MuzzleOffset>(
            json!({ "side": 0.15, "down": 0.12, "forward": 0.6, "frwd": 1.0 }),
        )
        .expect_err("an unknown field is refused");

        assert!(error.to_string().contains("frwd"), "{error}");
    }

    proptest! {
        #[test]
        fn the_line_from_the_muzzle_to_the_aim_point_passes_through_it(
            side in 0.0f32..=1.5,
            down in 0.0f32..=1.5,
            // Capped below `CONVERGENCE.min`: a muzzle ahead of the floor would aim backward.
            // That a forward offset above `min` is accepted is a known hole in the spec,
            // recorded on the issue.
            ahead in 0.05f32..=0.9,
            yaw in -3.1f32..3.1,
            pitch in -1.4f32..1.4,
            hit in prop::option::of(0.0f32..300.0),
        ) {
            let offset = MuzzleOffset::new(side, down, ahead).expect("in range");
            let forward = Vec3::new(
                pitch.cos() * yaw.sin(),
                pitch.sin(),
                pitch.cos() * yaw.cos(),
            );
            let right = forward.cross(Vec3::Y).normalize();
            let up = right.cross(forward);
            let eye = Vec3::new(3.0, 1.6, -2.0);
            let muzzle = offset.place(eye, right, up, forward);

            let aim = aim_point(eye, forward, hit, CONVERGENCE);

            let along = (aim - eye).dot(forward);
            let expected = hit.map_or(100.0, |distance| distance.max(1.0));
            prop_assert!((along - expected).abs() < 1e-2, "{along} vs {expected}");
            prop_assert!(((aim - eye) - forward * along).length() < 1e-2, "the aim point is on the crosshair ray");
            let line = (aim - muzzle).normalize();
            prop_assert!(line.dot(forward) > 0.0, "the line points forward: {line:?}");
        }
    }
}

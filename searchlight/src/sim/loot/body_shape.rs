//! The lines a fallen body lies along, and the distance between two lines.

use glam::{Affine3A, Quat, Vec3};
use moho_level::Model;
use moho_level::humanoid::{Bone, Humanoid};

use super::DeadBody;

/// The bones the eleven lines of a body run between: the spine, both arms and both legs.
const LINES: [(Bone, Bone); 11] = [
    (Bone::Pelvis, Bone::Spine),
    (Bone::Spine, Bone::Neck),
    (Bone::Neck, Bone::Head),
    (Bone::UpperArmL, Bone::LowerArmL),
    (Bone::LowerArmL, Bone::HandL),
    (Bone::UpperArmR, Bone::LowerArmR),
    (Bone::LowerArmR, Bone::HandR),
    (Bone::ThighL, Bone::CalfL),
    (Bone::CalfL, Bone::FootL),
    (Bone::ThighR, Bone::CalfR),
    (Bone::CalfR, Bone::FootR),
];

/// A squared length below which a line counts as a point.
const POINT: f32 = 1e-12;

/// A line between two world points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Segment {
    pub(super) from: Vec3,
    pub(super) to: Vec3,
}

impl Segment {
    /// How far along `self` (0 to 1) it comes closest to `other`, and the distance there.
    ///
    /// A zero-length line counts as a point, and parallel lines give the first point of `self`
    /// that is closest, so nothing divides by zero.
    pub(super) fn closest_to(self, other: Segment) -> (f32, f32) {
        let mine = self.to - self.from;
        let theirs = other.to - other.from;
        let offset = self.from - other.from;
        let (mine_sq, theirs_sq) = (mine.length_squared(), theirs.length_squared());
        let (mine_off, theirs_off) = (mine.dot(offset), theirs.dot(offset));
        let (at_mine, at_theirs) = if mine_sq <= POINT && theirs_sq <= POINT {
            (0.0, 0.0)
        } else if mine_sq <= POINT {
            (0.0, (theirs_off / theirs_sq).clamp(0.0, 1.0))
        } else if theirs_sq <= POINT {
            ((-mine_off / mine_sq).clamp(0.0, 1.0), 0.0)
        } else {
            let mixed = mine.dot(theirs);
            let spread = mine_sq * theirs_sq - mixed * mixed;
            let first = if spread > 1e-6 * mine_sq * theirs_sq {
                ((mixed * theirs_off - mine_off * theirs_sq) / spread).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let second = (mixed * first + theirs_off) / theirs_sq;
            if second < 0.0 {
                ((-mine_off / mine_sq).clamp(0.0, 1.0), 0.0)
            } else if second > 1.0 {
                (((mixed - mine_off) / mine_sq).clamp(0.0, 1.0), 1.0)
            } else {
                (first, second)
            }
        };
        let distance = (self.from + mine * at_mine).distance(other.from + theirs * at_theirs);
        (at_mine, distance)
    }
}

/// The lines `dead` lies along now: the eleven bone lines of the pose it is drawn in, rooted as
/// the renderer roots it, or one zero-length line at its point when it has no animator or `model`
/// is `None`.
///
/// # Panics
/// When `model` lacks a humanoid bone; [`crate::body::check`] refuses such a body at launch.
pub(super) fn body_segments(dead: &DeadBody, model: Option<&Model>) -> Vec<Segment> {
    let (Some(animator), Some(model)) = (dead.animator.as_ref(), model) else {
        return vec![Segment {
            from: dead.point,
            to: dead.point,
        }];
    };
    let humanoid = Humanoid::of(model).expect("the enemy body was checked for humanoid bones");
    let pose = animator.pose(model);
    let root = Affine3A::from_rotation_translation(Quat::from_rotation_y(dead.yaw), dead.point);
    let at = |bone| Vec3::from((root * humanoid.bone(&pose, bone)).translation);
    LINES
        .iter()
        .map(|&(from, to)| Segment {
            from: at(from),
            to: at(to),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// Samples per line in the brute-force search; the grid has the square of this many pairs.
    const SAMPLES: u8 = 41;

    fn at(segment: Segment, along: f32) -> Vec3 {
        segment.from.lerp(segment.to, along)
    }

    /// The distance from `point` to the nearest point of `segment`.
    fn distance_to_line(point: Vec3, segment: Segment) -> f32 {
        let direction = segment.to - segment.from;
        let length_squared = direction.length_squared();
        let along = if length_squared > 0.0 {
            ((point - segment.from).dot(direction) / length_squared).clamp(0.0, 1.0)
        } else {
            0.0
        };
        point.distance(at(segment, along))
    }

    /// The smallest distance over a grid of point pairs, one point from each line.
    fn sampled_closest(a: Segment, b: Segment) -> f32 {
        let mut closest = f32::INFINITY;
        for i in 0..SAMPLES {
            for j in 0..SAMPLES {
                let s = f32::from(i) / f32::from(SAMPLES - 1);
                let u = f32::from(j) / f32::from(SAMPLES - 1);
                closest = closest.min(at(a, s).distance(at(b, u)));
            }
        }
        closest
    }

    /// A point on a coarse grid, so that lines are often parallel, crossing or meeting.
    fn grid_point() -> impl Strategy<Value = Vec3> {
        (-3_i8..=3, -3_i8..=3, -3_i8..=3)
            .prop_map(|(x, y, z)| Vec3::new(f32::from(x), f32::from(y), f32::from(z)))
    }

    fn free_point() -> impl Strategy<Value = Vec3> {
        (-5.0_f32..5.0, -5.0_f32..5.0, -5.0_f32..5.0).prop_map(|(x, y, z)| Vec3::new(x, y, z))
    }

    fn segment() -> impl Strategy<Value = Segment> {
        let line = |point: BoxedStrategy<Vec3>| {
            (point.clone(), point).prop_map(|(from, to)| Segment { from, to })
        };
        prop_oneof![
            line(grid_point().boxed()),
            line(free_point().boxed()),
            free_point().prop_map(|point| Segment {
                from: point,
                to: point,
            }),
        ]
    }

    /// `of` moved along its own direction and sideways, so it runs parallel to `of`.
    fn parallel_to(of: Segment, shift: Vec3, scale: f32) -> Segment {
        let direction = of.to - of.from;
        Segment {
            from: of.from + shift,
            to: of.from + shift + direction * scale,
        }
    }

    proptest! {
        #[test]
        fn the_closest_approach_is_no_farther_than_any_sampled_pair(
            a in segment(),
            b in segment(),
        ) {
            let (along, distance) = a.closest_to(b);

            prop_assert!((0.0..=1.0).contains(&along), "along {} is off the line", along);
            prop_assert!(distance.is_finite(), "the distance is {}", distance);
            let sampled = sampled_closest(a, b);
            prop_assert!(
                distance <= sampled + 1e-4,
                "{} is farther than a sampled pair at {}",
                distance,
                sampled
            );
            let there = distance_to_line(at(a, along), b);
            prop_assert!(
                (there - distance).abs() <= 1e-3 * (1.0 + distance),
                "the point {} along is {} from the other line, not the {} reported",
                along,
                there,
                distance
            );
        }

        #[test]
        fn parallel_lines_have_a_finite_closest_approach(
            base in segment(),
            shift in grid_point(),
            scale in -2.0_f32..2.0,
        ) {
            let other = parallel_to(base, shift, scale);

            let (along, distance) = base.closest_to(other);

            prop_assert!((0.0..=1.0).contains(&along), "along {} is off the line", along);
            prop_assert!(distance.is_finite(), "the distance is {}", distance);
            prop_assert!(distance <= sampled_closest(base, other) + 1e-4);
        }
    }

    #[test]
    fn two_zero_length_lines_are_as_far_apart_as_their_points() {
        let a = Segment {
            from: Vec3::new(1.0, 2.0, 3.0),
            to: Vec3::new(1.0, 2.0, 3.0),
        };
        let b = Segment {
            from: Vec3::new(1.0, 2.0, 7.0),
            to: Vec3::new(1.0, 2.0, 7.0),
        };

        let (_, distance) = a.closest_to(b);

        assert!((distance - 4.0).abs() < 1e-5, "{distance}");
    }

    #[test]
    fn crossing_lines_meet_where_they_cross() {
        let a = Segment {
            from: Vec3::new(-1.0, 0.0, 0.0),
            to: Vec3::new(3.0, 0.0, 0.0),
        };
        let b = Segment {
            from: Vec3::new(0.0, -2.0, 0.0),
            to: Vec3::new(0.0, 2.0, 0.0),
        };

        let (along, distance) = a.closest_to(b);

        assert!((along - 0.25).abs() < 1e-5, "{along}");
        assert!(distance.abs() < 1e-5, "{distance}");
    }

    #[test]
    fn a_zero_length_look_on_a_line_is_no_distance_from_it() {
        let point = Vec3::new(0.0, 1.6, 0.0);
        let look = Segment {
            from: point,
            to: point,
        };
        let line = Segment {
            from: Vec3::new(0.0, 1.6, -1.0),
            to: Vec3::new(0.0, 1.6, 1.0),
        };

        let (along, distance) = look.closest_to(line);

        assert_eq!(along, 0.0);
        assert_eq!(distance, 0.0);
    }

    #[test]
    fn a_zero_length_look_on_a_zero_length_line_is_no_distance_from_it() {
        let point = Vec3::new(0.0, 1.6, 0.0);
        let both = Segment {
            from: point,
            to: point,
        };

        let (along, distance) = both.closest_to(both);

        assert_eq!(along, 0.0);
        assert_eq!(distance, 0.0);
    }

    #[test]
    fn a_look_straight_down_onto_a_line_ends_at_its_nearest_point() {
        let look = Segment {
            from: Vec3::new(0.0, 1.6, 0.0),
            to: Vec3::new(0.0, -0.9, 0.0),
        };
        let line = Segment {
            from: Vec3::new(-0.5, 0.1, 0.0),
            to: Vec3::new(0.5, 0.1, 0.0),
        };

        let (along, distance) = look.closest_to(line);

        assert!((along - 0.6).abs() < 1e-5, "{along}");
        assert!(distance.abs() < 1e-5, "{distance}");
    }
}

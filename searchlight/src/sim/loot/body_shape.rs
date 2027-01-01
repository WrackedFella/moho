//! The lines a fallen body lies along, and the distance between two lines.

use glam::Vec3;
use moho_level::Model;

use super::DeadBody;

/// A line between two world points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Segment {
    pub(super) from: Vec3,
    pub(super) to: Vec3,
}

impl Segment {
    /// How far along `self` (0 to 1) it comes closest to `other`, and the distance there.
    pub(super) fn closest_to(self, _other: Segment) -> (f32, f32) {
        (0.0, f32::INFINITY)
    }
}

/// The lines `dead` lies along now.
pub(super) fn body_segments(_dead: &DeadBody, _model: Option<&Model>) -> Vec<Segment> {
    Vec::new()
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
}

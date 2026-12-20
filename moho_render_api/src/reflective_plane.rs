//! Reflective planes: flat rectangles a game declares and the engine draws the scene reflected in.

use glam::Vec3;
use std::fmt;

/// Stable, game-chosen key for one reflective plane.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReflectivePlaneId(pub u64);

/// What a plane reflects like.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReflectiveKind {
    /// A flat mirror.
    Mirror,
}

/// A flat rectangle in world space the engine draws reflecting the scene.
///
/// `normal` is a unit vector facing the viewer side and `up` a unit vector in the plane;
/// the rectangle spans `half_extents[0]` metres along `up x normal` and `half_extents[1]`
/// along `up`, either side of `origin`. Build one with [`ReflectivePlane::new`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ReflectivePlane {
    kind: ReflectiveKind,
    origin: Vec3,
    normal: Vec3,
    up: Vec3,
    half_extents: [f32; 2],
}

/// Why a [`ReflectivePlane`] was refused.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReflectivePlaneError {
    /// A coordinate or extent is NaN or infinite.
    NotFinite,
    /// `normal` or `up` is not a unit vector.
    NonUnitAxis,
    /// `normal` and `up` are not perpendicular.
    SkewedAxes,
    /// A half extent is zero or negative.
    EmptyExtent,
}

impl fmt::Display for ReflectivePlaneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFinite => write!(f, "a coordinate or extent is not finite"),
            Self::NonUnitAxis => write!(f, "normal and up must be unit vectors"),
            Self::SkewedAxes => write!(f, "normal and up must be perpendicular"),
            Self::EmptyExtent => write!(f, "half extents must be positive"),
        }
    }
}

impl std::error::Error for ReflectivePlaneError {}

/// How far from 1 an axis length, or from 0 the axes' dot product, may be and still count
/// as unit or perpendicular: room for an axis built from rounded `f32` maths.
const AXIS_TOLERANCE: f32 = 1e-4;

impl ReflectivePlane {
    /// A plane, refusing non-finite values, non-unit or non-perpendicular axes and
    /// extents that are not positive.
    pub fn new(
        kind: ReflectiveKind,
        origin: Vec3,
        normal: Vec3,
        up: Vec3,
        half_extents: [f32; 2],
    ) -> Result<Self, ReflectivePlaneError> {
        let finite = origin.is_finite()
            && normal.is_finite()
            && up.is_finite()
            && half_extents.iter().all(|e| e.is_finite());
        if !finite {
            return Err(ReflectivePlaneError::NotFinite);
        }
        let is_unit = |axis: Vec3| (axis.length() - 1.0).abs() <= AXIS_TOLERANCE;
        if !is_unit(normal) || !is_unit(up) {
            return Err(ReflectivePlaneError::NonUnitAxis);
        }
        if normal.dot(up).abs() > AXIS_TOLERANCE {
            return Err(ReflectivePlaneError::SkewedAxes);
        }
        if half_extents.iter().any(|e| *e <= 0.0) {
            return Err(ReflectivePlaneError::EmptyExtent);
        }
        Ok(Self {
            kind,
            origin,
            normal,
            up,
            half_extents,
        })
    }

    /// What the plane reflects like.
    #[must_use]
    pub fn kind(&self) -> ReflectiveKind {
        self.kind
    }

    /// The rectangle's centre.
    #[must_use]
    pub fn origin(&self) -> Vec3 {
        self.origin
    }

    /// The unit vector facing the viewer side.
    #[must_use]
    pub fn normal(&self) -> Vec3 {
        self.normal
    }

    /// The unit vector in the plane the second half extent runs along.
    #[must_use]
    pub fn up(&self) -> Vec3 {
        self.up
    }

    /// The half extents along [`Self::right`] and [`Self::up`], in metres.
    #[must_use]
    pub fn half_extents(&self) -> [f32; 2] {
        self.half_extents
    }

    /// The in-plane axis `up x normal` the first half extent runs along.
    pub fn right(&self) -> Vec3 {
        self.up.cross(self.normal)
    }

    /// The rectangle's four corners, in no promised order.
    pub fn corners(&self) -> [Vec3; 4] {
        let u = self.right() * self.half_extents[0];
        let v = self.up * self.half_extents[1];
        [
            self.origin - u - v,
            self.origin + u - v,
            self.origin + u + v,
            self.origin - u + v,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const TOLERANCE: f32 = 1e-4;

    fn mirror(
        origin: Vec3,
        normal: Vec3,
        up: Vec3,
        half_extents: [f32; 2],
    ) -> Result<ReflectivePlane, ReflectivePlaneError> {
        ReflectivePlane::new(ReflectiveKind::Mirror, origin, normal, up, half_extents)
    }

    fn contains_near(corners: &[Vec3; 4], expected: Vec3) -> bool {
        corners.iter().any(|c| c.distance(expected) < TOLERANCE)
    }

    #[test]
    fn corners_span_the_half_extents_along_right_and_up() {
        let origin = Vec3::new(3.5, 2.0, 11.74);
        let plane = mirror(origin, Vec3::NEG_Z, Vec3::Y, [2.5, 1.5]).expect("a valid plane");

        let corners = plane.corners();

        assert_eq!(plane.right(), Vec3::Y.cross(Vec3::NEG_Z));
        for (u, v) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let expected = origin + plane.right() * (2.5 * u) + Vec3::Y * (1.5 * v);
            assert!(
                contains_near(&corners, expected),
                "no corner near {expected:?}, corners = {corners:?}"
            );
        }
    }

    #[test]
    fn corners_follow_a_tilted_plane() {
        let normal = Vec3::new(1.0, 1.0, 0.0).normalize();
        let up = Vec3::Z;
        let origin = Vec3::new(-4.0, 1.0, 2.0);
        let plane = mirror(origin, normal, up, [0.5, 3.0]).expect("a valid plane");

        let corners = plane.corners();

        let right = up.cross(normal);
        assert!(
            plane.right().distance(right) < TOLERANCE,
            "{:?}",
            plane.right()
        );
        for (u, v) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let expected = origin + right * (0.5 * u) + up * (3.0 * v);
            assert!(
                contains_near(&corners, expected),
                "no corner near {expected:?}, corners = {corners:?}"
            );
        }
    }

    proptest! {
        #[test]
        fn every_corner_lies_in_the_plane_at_the_half_extent_diagonal(
            heading in 0.0f32..std::f32::consts::TAU,
            half_u in 0.1f32..20.0,
            half_v in 0.1f32..20.0,
            ox in -50.0f32..50.0,
            oz in -50.0f32..50.0,
        ) {
            let normal = Vec3::new(heading.cos(), 0.0, heading.sin());
            let origin = Vec3::new(ox, 2.0, oz);
            let plane = mirror(origin, normal, Vec3::Y, [half_u, half_v]).expect("a valid plane");

            for corner in plane.corners() {
                let offset = corner - origin;

                prop_assert!(offset.dot(normal).abs() < 1e-3, "{offset:?} leaves the plane");
                let diagonal = (half_u * half_u + half_v * half_v).sqrt();
                prop_assert!((offset.length() - diagonal).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn non_unit_or_skewed_axes_are_refused() {
        let origin = Vec3::ZERO;
        let extents = [1.0, 1.0];

        let long_normal = mirror(origin, Vec3::new(0.0, 0.0, 2.0), Vec3::Y, extents);
        let long_up = mirror(origin, Vec3::Z, Vec3::new(0.0, 0.5, 0.0), extents);
        let zero_normal = mirror(origin, Vec3::ZERO, Vec3::Y, extents);
        let skewed = mirror(
            origin,
            Vec3::Z,
            Vec3::new(0.0, 1.0, 1.0).normalize(),
            extents,
        );
        let parallel = mirror(origin, Vec3::Y, Vec3::Y, extents);

        assert_eq!(long_normal, Err(ReflectivePlaneError::NonUnitAxis));
        assert_eq!(long_up, Err(ReflectivePlaneError::NonUnitAxis));
        assert_eq!(zero_normal, Err(ReflectivePlaneError::NonUnitAxis));
        assert_eq!(skewed, Err(ReflectivePlaneError::SkewedAxes));
        assert_eq!(parallel, Err(ReflectivePlaneError::SkewedAxes));
    }

    #[test]
    fn a_unit_perpendicular_pair_is_accepted_up_to_rounding() {
        let normal = Vec3::new(0.6, 0.0, 0.8);
        let up = Vec3::Y;

        let plane = mirror(Vec3::new(1.0, 2.0, 3.0), normal, up, [1.0, 2.0]);

        let plane = plane.expect("a unit, perpendicular pair is a plane");
        assert_eq!(plane.kind, ReflectiveKind::Mirror);
        assert_eq!(plane.origin, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(plane.normal, normal);
        assert_eq!(plane.up, up);
        assert_eq!(plane.half_extents, [1.0, 2.0]);
    }

    #[test]
    fn a_negative_half_extent_on_either_axis_is_refused() {
        let at = |extents: [f32; 2]| mirror(Vec3::ZERO, Vec3::Z, Vec3::Y, extents);

        assert_eq!(at([-2.0, 1.0]), Err(ReflectivePlaneError::EmptyExtent));
        assert_eq!(at([1.0, -2.0]), Err(ReflectivePlaneError::EmptyExtent));
        assert_eq!(at([-2.0, -2.0]), Err(ReflectivePlaneError::EmptyExtent));
    }

    #[test]
    fn a_tiny_positive_half_extent_is_accepted() {
        let plane = mirror(Vec3::ZERO, Vec3::Z, Vec3::Y, [1e-3, 1e-3]);

        let plane = plane.expect("a tiny but positive extent is a plane");
        assert_eq!(plane.half_extents, [1e-3, 1e-3]);
    }

    #[test]
    fn zero_or_non_finite_extents_are_refused() {
        let at = |extents: [f32; 2]| mirror(Vec3::ZERO, Vec3::Z, Vec3::Y, extents);

        assert_eq!(at([0.0, 1.0]), Err(ReflectivePlaneError::EmptyExtent));
        assert_eq!(at([1.0, 0.0]), Err(ReflectivePlaneError::EmptyExtent));
        assert_eq!(at([-1.0, 1.0]), Err(ReflectivePlaneError::EmptyExtent));
        assert_eq!(at([f32::NAN, 1.0]), Err(ReflectivePlaneError::NotFinite));
        assert_eq!(
            at([1.0, f32::INFINITY]),
            Err(ReflectivePlaneError::NotFinite)
        );
        assert_eq!(
            mirror(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::Z, Vec3::Y, [1.0, 1.0]),
            Err(ReflectivePlaneError::NotFinite)
        );
        assert_eq!(
            mirror(
                Vec3::ZERO,
                Vec3::new(f32::NAN, 0.0, 1.0),
                Vec3::Y,
                [1.0, 1.0]
            ),
            Err(ReflectivePlaneError::NotFinite)
        );
    }
}

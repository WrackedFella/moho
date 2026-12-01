//! The two-bone reach shared by the feet and the hands.

use glam::{Affine3A, Vec3};

use crate::Model;

/// The unit direction the middle joint bends away from the root-to-end direction `along`: the
/// clip joint's own side, or `fallbacks.0` when the clip limb is straight and has no plane, then
/// `fallbacks.1` when that is parallel to `along`.
pub(crate) fn bend_pole(
    _root: Vec3,
    _mid: Vec3,
    _end: Vec3,
    _along: Vec3,
    _fallbacks: (Vec3, Vec3),
) -> Vec3 {
    Vec3::ZERO
}

/// Turn the root and mid subtrees of `nodes` so that `joints[2]` lands on `end_goal` within
/// reach, the mid joint bending as [`bend_pole`] says.
pub(crate) fn reach(
    _model: &Model,
    _nodes: &mut [Affine3A],
    _mask: &mut [bool],
    _joints: [usize; 3],
    _end_goal: Vec3,
    _fallbacks: (Vec3, Vec3),
) {
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::bend_pole;

    const ARM: (Vec3, Vec3) = (Vec3::NEG_Y, Vec3::NEG_Z);

    fn assert_near(actual: Vec3, expected: Vec3, what: &str) {
        assert!(
            actual.abs_diff_eq(expected, 1e-5),
            "{what}: {actual} != {expected}"
        );
    }

    fn perpendicular(v: Vec3, along: Vec3) -> Vec3 {
        (v - along * v.dot(along)).normalize()
    }

    #[test]
    fn a_straight_arm_bends_its_elbow_down_then_back() {
        let (shoulder, elbow, wrist) = (
            Vec3::new(0.1, 1.0, 0.1),
            Vec3::new(0.3, 0.5, 0.2),
            Vec3::new(0.5, 0.0, 0.3),
        );
        let slanted = (wrist - shoulder).normalize();

        let down = bend_pole(shoulder, elbow, wrist, slanted, ARM);

        assert_near(down, perpendicular(Vec3::NEG_Y, slanted), "down fallback");

        let (shoulder, elbow, wrist) = (
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.5, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
        );

        let hanging = bend_pole(shoulder, elbow, wrist, Vec3::NEG_Y, ARM);
        let raised = bend_pole(shoulder, elbow, wrist, Vec3::Y, ARM);

        assert_near(hanging, Vec3::NEG_Z, "back when the arm points down");
        assert_near(raised, Vec3::NEG_Z, "back when the arm points up");
    }

    #[test]
    fn a_bent_clip_arm_keeps_its_elbow_side() {
        let (shoulder, elbow, wrist) = (
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.25, 1.2, 0.0),
            Vec3::new(0.5, 1.0, 0.0),
        );

        let pole = bend_pole(shoulder, elbow, wrist, Vec3::X, ARM);

        assert_near(pole, Vec3::Y, "the elbow stays up, not down");

        let turned = (Vec3::new(1.0, 0.0, 1.0)).normalize();
        let pole = bend_pole(shoulder, elbow, wrist, turned, ARM);

        assert_near(
            pole,
            perpendicular(elbow - shoulder, turned),
            "the clip's side, projected off the new direction",
        );
    }
}

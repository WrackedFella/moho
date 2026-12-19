//! Where a character's eye sits on its body.

use glam::{Affine3A, Quat, Vec3};

/// Where a character's eye sits on its body: a pivot node and an offset in the view's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eye {
    /// Index into `Model::nodes`: the point the view turns about, the top of the neck
    /// (a mannequin rig's `head` bone origin).
    pub pivot: usize,
    /// The eye from the pivot in the view's frame: +Z ahead along the view, +Y up, +X the view's left.
    pub offset: Vec3,
}

impl Eye {
    /// The eye in the world: the pivot's posed origin placed by `root`, plus `offset` turned by `view`.
    ///
    /// Only the pivot's translation is read, never its rotation, so a clip's roll or pitch
    /// noise on the pivot node does not reach the view.
    ///
    /// # Panics
    /// When `pivot` is not an index into `nodes`.
    pub fn point(&self, nodes: &[Affine3A], root: Affine3A, view: Quat) -> Vec3 {
        assert!(
            self.pivot < nodes.len(),
            "eye pivot {} is not a node of the pose (count {})",
            self.pivot,
            nodes.len()
        );
        root.transform_point3(Vec3::from(nodes[self.pivot].translation)) + view * self.offset
    }

    /// The drawn eye: `steady` plus `share` of the way to `posed`, where `steady` is read from
    /// [`crate::anim::Animator::steady_pose`] and `posed` from its `pose`, both on the frame's
    /// view. `share` is clamped to `[0, 1]`: exactly `steady` at 0, exactly `posed` at 1.
    ///
    /// Presentation calls this; the sim reads the steady eye and never a share.
    ///
    /// # Panics
    /// In debug builds, when `share` or a component of `steady` or `posed` is not finite.
    pub fn bobbed(steady: Vec3, posed: Vec3, share: f32) -> Vec3 {
        debug_assert!(
            share.is_finite() && steady.is_finite() && posed.is_finite(),
            "bobbed inputs must be finite, got steady {steady}, posed {posed}, share {share}"
        );
        let share = share.clamp(0.0, 1.0);
        if share == 0.0 {
            steady
        } else if share == 1.0 {
            posed
        } else {
            steady + (posed - steady) * share
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use glam::{Affine3A, Quat, Vec3};

    use super::Eye;

    fn assert_near(actual: Vec3, expected: Vec3) {
        assert!(actual.abs_diff_eq(expected, 1e-5), "{actual} != {expected}");
    }

    #[test]
    fn point_with_rotated_pivot_matches_unrotated_pivot_of_same_translation() {
        let eye = Eye {
            pivot: 1,
            offset: Vec3::new(0.0, 0.1, 0.2),
        };
        let at = Vec3::new(0.3, 1.5, -0.2);
        let plain = [Affine3A::IDENTITY, Affine3A::from_translation(at)];
        let rolled = [
            Affine3A::IDENTITY,
            Affine3A::from_rotation_translation(
                Quat::from_euler(glam::EulerRot::XYZ, 0.7, -1.1, 2.0),
                at,
            ),
        ];
        let root = Affine3A::from_rotation_translation(
            Quat::from_rotation_y(0.4),
            Vec3::new(1.0, 0.0, 2.0),
        );
        let view = Quat::from_rotation_x(-0.3);

        let from_plain = eye.point(&plain, root, view);
        let from_rolled = eye.point(&rolled, root, view);

        assert_near(from_rolled, from_plain);
    }

    #[test]
    fn point_places_pivot_by_root_and_turns_offset_by_view() {
        let eye = Eye {
            pivot: 1,
            offset: Vec3::new(0.0, 0.1, 0.2),
        };
        let nodes = [
            Affine3A::from_translation(Vec3::new(9.0, 9.0, 9.0)),
            Affine3A::from_translation(Vec3::new(0.0, 0.0, 1.0)),
        ];
        let root = Affine3A::from_rotation_translation(
            Quat::from_rotation_y(FRAC_PI_2),
            Vec3::new(1.0, 2.0, 3.0),
        );
        let view = Quat::from_rotation_x(FRAC_PI_2);

        let point = eye.point(&nodes, root, view);

        // Pivot (0,0,1) turned a quarter about Y is (1,0,0), placed to (2,2,3); the offset
        // turned a quarter about X is (0,-0.2,0.1).
        assert_near(point, Vec3::new(2.0, 1.8, 3.1));
    }

    #[test]
    #[should_panic(expected = "eye pivot")]
    fn point_with_pivot_outside_pose_panics() {
        let eye = Eye {
            pivot: 2,
            offset: Vec3::ZERO,
        };
        let nodes = [Affine3A::IDENTITY, Affine3A::IDENTITY];

        eye.point(&nodes, Affine3A::IDENTITY, Quat::IDENTITY);
    }

    const STEADY: Vec3 = Vec3::new(1.0, 2.0, 3.0);
    const POSED: Vec3 = Vec3::new(1.5, 1.0, 3.25);

    #[test]
    fn bobbed_clamps_share_outside_0_to_1() {
        for below in [-0.5, -1.0, -1e6] {
            assert_eq!(Eye::bobbed(STEADY, POSED, below), STEADY, "share {below}");
        }
        for above in [1.5, 2.0, 1e6] {
            assert_eq!(Eye::bobbed(STEADY, POSED, above), POSED, "share {above}");
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "finite")]
    fn bobbed_with_a_nan_share_panics_in_debug_builds() {
        Eye::bobbed(STEADY, POSED, f32::NAN);
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "finite")]
    fn bobbed_with_a_non_finite_steady_eye_panics_in_debug_builds() {
        Eye::bobbed(Vec3::new(f32::NAN, 0.0, 0.0), POSED, 0.5);
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "finite")]
    fn bobbed_with_a_non_finite_posed_eye_panics_in_debug_builds() {
        Eye::bobbed(STEADY, Vec3::new(0.0, f32::INFINITY, 0.0), 0.5);
    }

    #[test]
    fn bobbed_at_a_quarter_share_is_a_quarter_of_the_way_from_steady_to_posed() {
        let eye = Eye::bobbed(STEADY, POSED, 0.25);

        assert_near(eye, Vec3::new(1.125, 1.75, 3.0625));
    }

    #[test]
    fn bobbed_at_the_ends_of_the_range_is_exactly_one_input_even_for_awkward_values() {
        let steady = Vec3::new(0.1, 1.7, -3.3);
        let posed = Vec3::new(0.7, 1.9, 2.9);

        assert_eq!(Eye::bobbed(steady, posed, 0.0), steady);
        assert_eq!(Eye::bobbed(steady, posed, 1.0), posed);
    }
}

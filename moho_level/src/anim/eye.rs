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
}

//! Where a character's eye sits on its posed body.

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
    /// Only the pivot's translation is read; its rotation never is, so clip roll and pitch
    /// noise never reach the view.
    ///
    /// # Panics
    /// When `pivot` is not an index into `nodes`.
    pub fn point(&self, nodes: &[Affine3A], root: Affine3A, view: Quat) -> Vec3 {
        let pivot = nodes.get(self.pivot).unwrap_or_else(|| {
            panic!(
                "eye pivot {} is not a node of the pose ({} nodes)",
                self.pivot,
                nodes.len()
            )
        });
        root.transform_point3(Vec3::from(pivot.translation)) + view * self.offset
    }
}

#[cfg(test)]
mod tests {
    use glam::{Affine3A, Quat, Vec3};

    use super::Eye;

    #[test]
    fn the_pivot_rotation_is_never_read() {
        let eye = Eye {
            pivot: 0,
            offset: Vec3::new(0.0, 0.08, 0.1),
        };
        let rolled = Affine3A::from_rotation_translation(
            Quat::from_rotation_z(1.0),
            Vec3::new(1.0, 2.0, 3.0),
        );

        let point = eye.point(&[rolled], Affine3A::IDENTITY, Quat::IDENTITY);

        assert!(
            point.abs_diff_eq(Vec3::new(1.0, 2.08, 3.1), 1e-6),
            "{point:?}"
        );
    }
}

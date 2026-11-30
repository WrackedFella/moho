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

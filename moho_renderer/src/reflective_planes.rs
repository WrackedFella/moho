//! Renderer-side store of reflective planes keyed by [`ReflectivePlaneId`].

use moho_render_api::{ReflectivePlane, ReflectivePlaneId};
use std::collections::BTreeMap;

/// The reflective planes a game has declared, drawn each frame until removed.
///
/// Kept in id order so the order planes reach the backend is deterministic.
#[derive(Debug, Default)]
pub struct ReflectivePlanes {
    live: BTreeMap<ReflectivePlaneId, ReflectivePlane>,
}

impl ReflectivePlanes {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add or replace the plane under `id`.
    pub fn upsert(&mut self, id: ReflectivePlaneId, plane: ReflectivePlane) {
        self.live.insert(id, plane);
    }

    /// Remove the plane under `id`; an unknown id is a no-op.
    pub fn remove(&mut self, id: ReflectivePlaneId) {
        self.live.remove(&id);
    }

    pub fn clear(&mut self) {
        self.live.clear();
    }

    /// The declared planes in id order.
    pub fn planes(&self) -> Vec<ReflectivePlane> {
        self.live.values().copied().collect()
    }

    /// Replace the contents of `out` with the declared planes in id order, reusing its
    /// allocation.
    pub(crate) fn copy_into(&self, out: &mut Vec<ReflectivePlane>) {
        out.clear();
        out.extend(self.live.values().copied());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use moho_render_api::ReflectiveKind;

    fn plane_at(x: f32) -> ReflectivePlane {
        ReflectivePlane::new(
            ReflectiveKind::Mirror,
            Vec3::new(x, 0.0, 0.0),
            Vec3::Z,
            Vec3::Y,
            [1.0, 1.0],
        )
        .expect("a valid test plane")
    }

    fn xs(planes: &ReflectivePlanes) -> Vec<f32> {
        planes.planes().iter().map(|p| p.origin().x).collect()
    }

    #[test]
    fn upsert_replaces_and_remove_drops() {
        let mut planes = ReflectivePlanes::new();
        planes.upsert(ReflectivePlaneId(9), plane_at(9.0));
        planes.upsert(ReflectivePlaneId(2), plane_at(2.0));
        planes.upsert(ReflectivePlaneId(5), plane_at(5.0));

        assert_eq!(
            xs(&planes),
            vec![2.0, 5.0, 9.0],
            "id order, not insert order"
        );

        planes.upsert(ReflectivePlaneId(5), plane_at(50.0));

        assert_eq!(xs(&planes), vec![2.0, 50.0, 9.0], "replaced in place");

        planes.remove(ReflectivePlaneId(2));
        planes.remove(ReflectivePlaneId(404));

        assert_eq!(xs(&planes), vec![50.0, 9.0], "dropped, unknown id ignored");

        planes.clear();

        assert!(planes.planes().is_empty());
    }
}

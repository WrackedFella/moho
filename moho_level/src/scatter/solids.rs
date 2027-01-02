//! Collision for baked `solid` pieces: each piece's model gives a collision shape, and a cell's
//! solid pieces merge into one world mesh the game registers with its physics and navmesh.

use std::collections::BTreeMap;

use glam::{Affine3A, Quat, Vec3};
use moho_render_api::WorldMesh;

use super::bake::ScatterBake;
use super::{CellCoord, Interaction};
use crate::Model;

/// A node is a collision node when it is named this, or ends in `_collider`.
const COLLIDER: &str = "collider";

/// The triangles of a box on the eight corners `min + (x, y, z) * (max - min)`, outward facing;
/// corner `i` has x in bit 0, y in bit 1 and z in bit 2.
const BOX_TRIANGLES: [u32; 36] = [
    0, 2, 3, 0, 3, 1, // -z
    4, 5, 7, 4, 7, 6, // +z
    0, 4, 6, 0, 6, 2, // -x
    1, 3, 7, 1, 7, 5, // +x
    0, 1, 5, 0, 5, 4, // -y
    2, 6, 7, 2, 7, 3, // +y
];

/// Vertices and triangles gathered from many meshes, built into one [`WorldMesh`].
#[derive(Default)]
struct Merge {
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
}

impl Merge {
    /// Appends `mesh` with every vertex moved by `transform`.
    fn add(&mut self, mesh: &WorldMesh, transform: Affine3A) {
        let base = u32::try_from(self.positions.len())
            .expect("a merged collision mesh has fewer than 2^32 vertices");
        self.positions.extend(
            mesh.positions()
                .iter()
                .map(|&p| transform.transform_point3(Vec3::from(p)).to_array()),
        );
        self.indices
            .extend(mesh.indices().iter().map(|&i| base + i));
    }

    fn build(self) -> WorldMesh {
        let count = self.positions.len();
        WorldMesh::new(
            self.positions,
            vec![[0.0, 1.0, 0.0]; count],
            vec![1.0; count],
            vec![[0.0; 3]; count],
            vec![1.0; count],
            vec![0; count],
            self.indices,
        )
        .expect("merged channels all have one entry per vertex and whole triangles")
    }
}

/// Whether node `node` is a collision node or lies below one.
fn under_collider(model: &Model, node: usize) -> bool {
    let nodes = model.nodes();
    let mut at = Some(node);
    while let Some(index) = at {
        let is_collider = nodes[index]
            .name
            .as_deref()
            .is_some_and(|name| name == COLLIDER || name.ends_with("_collider"));
        if is_collider {
            return true;
        }
        at = nodes[index].parent;
    }
    false
}

/// The collision shape of one piece model: the meshes under a node named `collider` (or
/// `<anything>_collider`), else the 12-triangle box of level 0's bounds.
///
/// The mesh is in model space: each mesh sits where its node rests. A model with no vertices
/// gives an empty mesh.
pub fn piece_collision(model: &Model) -> WorldMesh {
    let mut merge = Merge::default();
    for mesh in model.meshes() {
        if under_collider(model, mesh.node) {
            merge.add(&mesh.mesh, model.nodes()[mesh.node].rest);
        }
    }
    if !merge.positions.is_empty() {
        return merge.build();
    }

    let corners = model
        .placements(Affine3A::IDENTITY)
        .flat_map(|(mesh, placed)| {
            model.meshes()[mesh]
                .mesh
                .positions()
                .iter()
                .map(move |&p| placed.transform_point3(Vec3::from(p)))
        })
        .fold(None, |corners: Option<(Vec3, Vec3)>, p| {
            Some(corners.map_or((p, p), |(min, max)| (min.min(p), max.max(p))))
        });
    let Some((min, max)) = corners else {
        return Merge::default().build();
    };
    Merge {
        positions: (0..8)
            .map(|corner| {
                let pick = |bit: u32, low: f32, high: f32| {
                    if corner & bit == 0 { low } else { high }
                };
                [
                    pick(1, min.x, max.x),
                    pick(2, min.y, max.y),
                    pick(4, min.z, max.z),
                ]
            })
            .collect(),
        indices: BOX_TRIANGLES.to_vec(),
    }
    .build()
}

/// One merged collision mesh per cell holding `solid` pieces, in ascending cell order.
/// `collision` gives the shape of a piece by its rule and piece index; each piece's shape is
/// scaled, turned about +Y and moved as its placement says.
///
/// # Panics
/// With a piece whose rule index the bake lacks. Loading a level refuses such a bake, so only
/// one built by hand can hold it.
pub fn solid_cells<'a>(
    bake: &ScatterBake,
    collision: &dyn Fn(u16, u16) -> &'a WorldMesh,
) -> Vec<(CellCoord, WorldMesh)> {
    let mut cells: BTreeMap<CellCoord, Merge> = BTreeMap::new();
    for piece in &bake.pieces {
        let rule = bake
            .rules
            .get(usize::from(piece.rule))
            .expect("a loaded bake has the rule of every piece");
        if rule.interaction != Interaction::Solid {
            continue;
        }
        let placement = Affine3A::from_scale_rotation_translation(
            Vec3::splat(piece.scale),
            Quat::from_rotation_y(piece.yaw),
            piece.position,
        );
        cells
            .entry(piece.cell)
            .or_default()
            .add(collision(piece.rule, piece.piece), placement);
    }
    cells
        .into_iter()
        .map(|(cell, merge)| (cell, merge.build()))
        .collect()
}

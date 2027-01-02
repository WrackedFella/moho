//! Collision for baked `solid` pieces: each piece's model gives a collision shape, and a cell's
//! solid pieces merge into one world mesh the game registers with its physics and navmesh.

use moho_render_api::WorldMesh;

use super::CellCoord;
use super::bake::ScatterBake;
use crate::Model;

/// The collision shape of one piece model: the meshes under a node named `collider` (or
/// `<anything>_collider`), else the 12-triangle box of level 0's bounds.
pub fn piece_collision(_model: &Model) -> WorldMesh {
    empty_mesh()
}

/// One merged collision mesh per cell holding `solid` pieces, in ascending cell order.
/// `collision` gives the shape of a piece by its rule and piece index.
pub fn solid_cells<'a>(
    _bake: &ScatterBake,
    _collision: &dyn Fn(u16, u16) -> &'a WorldMesh,
) -> Vec<(CellCoord, WorldMesh)> {
    Vec::new()
}

fn empty_mesh() -> WorldMesh {
    WorldMesh::new(
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )
    .expect("an empty mesh has matching channels")
}

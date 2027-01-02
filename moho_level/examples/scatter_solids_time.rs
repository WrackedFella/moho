//! Times keeping scatter out of solids: 1 km x 1 km of hills in 2 m triangles at 8 pieces per
//! m², with 200 buildings of about 4 000 triangles each. Prints the field's load time and the
//! mean time to place one cell, without and with the solids.
//!
//! Run with `cargo run --release -p moho_level --example scatter_solids_time`.

use std::io::Write;
use std::time::{Duration, Instant};

use moho_core::content::{ContentRoots, load_kind};
use moho_level::{CellCoord, ScatterField, ScatterRule, ScatterSurface};
use moho_render_api::WorldMesh;

const RULE: &str = "[meadow]\nmaterial = \"grass\"\ndensity = 8.0\n\
                    pieces = [{ model = \"scatter/grass_clump.glb\" }]\n";

const SIDE: f32 = 1000.0;
const QUAD: f32 = 2.0;
const BUILDINGS_PER_SIDE: usize = 15;
const BUILDINGS: usize = 200;
/// Quads per side of each face of a building: 6 faces of 2 x 18 x 18 = 3 888 triangles.
const FACE_QUADS: usize = 18;
/// A 256 m patch is 16 cells of 16 m a side.
const PATCH_CELLS_PER_SIDE: i32 = 16;

fn mesh_of(positions: Vec<[f32; 3]>, indices: Vec<u32>) -> WorldMesh {
    let n = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; n],
        vec![1.0; n],
        vec![[1.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        indices,
    )
    .expect("mesh is well formed")
}

fn hill(x: f32, z: f32) -> f32 {
    2.0 * (x * 0.05).sin() * (z * 0.07).cos() + 0.5 * (x * 0.3 + z * 0.2).sin()
}

/// The hills: a grid of 2 m quads centred on the origin, facing up.
fn hills() -> WorldMesh {
    let quads = (SIDE / QUAD) as usize;
    let side = quads + 1;
    let at = |i: usize| -SIDE / 2.0 + i as f32 * QUAD;
    let positions = (0..side * side)
        .map(|v| {
            let (x, z) = (at(v % side), at(v / side));
            [x, hill(x, z), z]
        })
        .collect();
    let mut indices = Vec::with_capacity(quads * quads * 6);
    for row in 0..quads {
        for col in 0..quads {
            let near = (row * side + col) as u32;
            let (right, far) = (near + 1, near + side as u32);
            indices.extend([near, far + 1, right, near, far, far + 1]);
        }
    }
    mesh_of(positions, indices)
}

/// A closed box from `min` to `max` with every face cut into `FACE_QUADS` x `FACE_QUADS` quads.
fn building(min: [f32; 3], max: [f32; 3]) -> WorldMesh {
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    // Each face: a fixed axis, its value, and whether it faces the positive side.
    for (axis, value, positive) in [
        (0, min[0], false),
        (0, max[0], true),
        (1, min[1], false),
        (1, max[1], true),
        (2, min[2], false),
        (2, max[2], true),
    ] {
        let (u_axis, v_axis) = ((axis + 1) % 3, (axis + 2) % 3);
        let base = positions.len() as u32;
        let side = FACE_QUADS + 1;
        for v in 0..side {
            for u in 0..side {
                let along =
                    |a: usize, k: usize| min[a] + (max[a] - min[a]) * k as f32 / FACE_QUADS as f32;
                let mut point = [0.0; 3];
                point[axis] = value;
                point[u_axis] = along(u_axis, u);
                point[v_axis] = along(v_axis, v);
                positions.push(point);
            }
        }
        for v in 0..FACE_QUADS {
            for u in 0..FACE_QUADS {
                let a = base + (v * side + u) as u32;
                let (b, c, d) = (a + 1, a + side as u32 + 1, a + side as u32);
                if positive {
                    indices.extend([a, b, c, a, c, d]);
                } else {
                    indices.extend([a, c, b, a, d, c]);
                }
            }
        }
    }
    mesh_of(positions, indices)
}

fn buildings() -> Vec<WorldMesh> {
    (0..BUILDINGS)
        .map(|n| {
            let (col, row) = (n % BUILDINGS_PER_SIDE, n / BUILDINGS_PER_SIDE);
            let pitch = SIDE / (BUILDINGS_PER_SIDE as f32 + 1.0);
            let x = -SIDE / 2.0 + pitch * (col as f32 + 1.0);
            let z = -SIDE / 2.0 + pitch * (row as f32 + 1.0);
            // Floors a little over the ground at the building's middle, so some pieces are cut.
            let floor = hill(x + 5.0, z + 5.0) + 0.3;
            building([x, -6.0, z], [x + 10.0, floor, z + 10.0])
        })
        .collect()
}

fn main() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("scatter.toml"), RULE).expect("write rule");
    let roots = ContentRoots::base(dir.path()).expect("content root");
    let rules = load_kind::<ScatterRule>(&roots, "scatter").expect("rule loads");
    let ground = hills();
    let solids: Vec<WorldMesh> = std::iter::once(ground.clone()).chain(buildings()).collect();
    let triangles: usize = solids.iter().map(|mesh| mesh.indices().len() / 3).sum();
    let field = || {
        ScatterField::new(
            [ScatterSurface {
                key: 0,
                mesh: &ground,
                material: "grass",
            }],
            rules.iter(),
            7,
            1.0,
        )
    };
    let mut out = std::io::stdout().lock();

    let started = Instant::now();
    let plain = field();
    let load_without = started.elapsed();
    let started = Instant::now();
    let kept = field().kept_clear_of(&solids, |_, _| 0.6);
    let load_with = started.elapsed();
    writeln!(
        out,
        "load: {load_without:?} without, {load_with:?} with {triangles} solid triangles \
         ({:?} more)",
        load_with.saturating_sub(load_without)
    )
    .expect("write stdout");

    let span = -PATCH_CELLS_PER_SIDE / 2..PATCH_CELLS_PER_SIDE / 2;
    let patch: Vec<CellCoord> = plain
        .cells()
        .filter(|cell| span.contains(&cell.x) && span.contains(&cell.z))
        .collect();
    let mean_place = |field: &ScatterField| -> (Duration, usize) {
        let started = Instant::now();
        let pieces: usize = patch
            .iter()
            .flat_map(|&cell| field.place_cell(cell))
            .map(|set| set.instances.len())
            .sum();
        (started.elapsed() / patch.len() as u32, pieces)
    };
    let (without, pieces_without) = mean_place(&plain);
    let (with, pieces_with) = mean_place(&kept);
    writeln!(
        out,
        "placing one cell, mean over {} cells: {without:?} without ({pieces_without} pieces), \
         {with:?} with ({pieces_with} pieces)",
        patch.len()
    )
    .expect("write stdout");
}

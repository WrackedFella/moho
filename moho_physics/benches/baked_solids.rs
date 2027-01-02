//! A tick of a world holding the baked solids of a 1 km x 1 km level: 50,000 one-metre boxes
//! merged into one trimesh per 16 m cell, with no character near. The world holds the cells
//! alone, no floor.

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, Criterion};
use moho_physics::{HitTag, PhysicsWorld};
use moho_render_api::{WorldMesh, WorldMeshId};

const DT: f32 = 1.0 / 60.0;
const SIDE_METRES: f32 = 1000.0;
const CELL_METRES: f32 = 16.0;
const PIECES: usize = 50_000;

/// The corners of a box, low to high on each axis, and its triangles.
const BOX_TRIANGLES: [u32; 36] = [
    0, 2, 3, 0, 3, 1, 4, 5, 7, 4, 7, 6, 0, 4, 6, 0, 6, 2, 1, 3, 7, 1, 7, 5, 0, 1, 5, 0, 5, 4, 2, 6,
    7, 2, 7, 3,
];

/// One cell's mesh: `count` 1 m boxes on a grid inside the cell whose corner is `(x, z)`.
fn cell_mesh(x: f32, z: f32, count: usize) -> WorldMesh {
    let mut positions = Vec::with_capacity(count * 8);
    let mut indices = Vec::with_capacity(count * 36);
    for piece in 0..count {
        let column = (piece % 4) as f32 * 4.0 + 1.0;
        let row = (piece / 4) as f32 * 4.0 + 1.0;
        let base = positions.len() as u32;
        for corner in 0..8_u32 {
            positions.push([
                x + column + (corner & 1) as f32,
                ((corner >> 1) & 1) as f32,
                z + row + (corner >> 2) as f32,
            ]);
        }
        indices.extend(BOX_TRIANGLES.iter().map(|i| base + i));
    }
    let vertices = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; vertices],
        vec![1.0; vertices],
        vec![[0.0; 3]; vertices],
        vec![1.0; vertices],
        vec![0; vertices],
        indices,
    )
    .expect("boxes have matching channels and whole triangles")
}

/// A world with the floor and every cell of the fixture registered, settled by one step.
fn baked_world() -> (PhysicsWorld, usize) {
    let mut world = PhysicsWorld::new();
    let cells_per_side = (SIDE_METRES / CELL_METRES) as usize;
    let cells = cells_per_side * cells_per_side;
    for index in 0..cells {
        let x = (index % cells_per_side) as f32 * CELL_METRES;
        let z = (index / cells_per_side) as f32 * CELL_METRES;
        // Spread the pieces evenly: the first `PIECES % cells` cells take one more.
        let count = PIECES / cells + usize::from(index < PIECES % cells);
        world.set_world_mesh(
            WorldMeshId(index as u64),
            &cell_mesh(x, z, count),
            HitTag(0),
        );
    }
    world.step(DT);
    (world, cells)
}

fn bench_baked_solids(c: &mut Criterion) {
    let (mut world, cells) = baked_world();
    let name = format!("baked_solids_{PIECES}_pieces_in_{cells}_cells_one_tick");
    c.bench_function(&name, |b| {
        b.iter(|| world.step(black_box(DT)));
    });
}

criterion_group!(benches, bench_baked_solids);
criterion_main!(benches);

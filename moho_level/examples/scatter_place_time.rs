//! Times scatter placement at 4 pieces per m² on a 2 km x 2 km grass plane: the cell index
//! build, then placing only the cells of a 256 m x 256 m patch at its centre.
//!
//! Run with `cargo run --release -p moho_level --example scatter_place_time`.

use std::io::Write;
use std::time::Instant;

use moho_core::content::{ContentRoots, load_kind};
use moho_level::{CellCoord, ScatterField, ScatterRule, ScatterSurface};
use moho_render_api::WorldMesh;

const RULE: &str = "[meadow]\nmaterial = \"grass\"\ndensity = 4.0\n\
                    pieces = [{ model = \"scatter/grass_clump.glb\" }]\n";

/// A flat plane centred on the origin, two triangles.
fn plane(side: f32) -> WorldMesh {
    let h = side / 2.0;
    WorldMesh::new(
        vec![[-h, 0.0, -h], [h, 0.0, -h], [h, 0.0, h], [-h, 0.0, h]],
        vec![[0.0, 1.0, 0.0]; 4],
        vec![1.0; 4],
        vec![[1.0; 3]; 4],
        vec![1.0; 4],
        vec![0; 4],
        vec![0, 2, 1, 0, 3, 2],
    )
    .expect("plane is well formed")
}

/// A 256 m patch is 16 cells of 16 m a side.
const PATCH_CELLS_PER_SIDE: i32 = 16;

fn main() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("scatter.toml"), RULE).expect("write rule");
    let roots = ContentRoots::base(dir.path()).expect("content root");
    let rules = load_kind::<ScatterRule>(&roots, "scatter").expect("rule loads");
    let surface = |mesh| ScatterSurface {
        key: 1,
        mesh,
        material: "grass",
    };
    let mut out = std::io::stdout().lock();

    let full = plane(2000.0);
    let started = Instant::now();
    let field = ScatterField::new([surface(&full)], rules.iter(), 7, 1.0);
    let index_time = started.elapsed();
    writeln!(
        out,
        "2 km plane: index of {} cells built in {index_time:?}",
        field.cells().count()
    )
    .expect("write stdout");

    let patch_cells = PATCH_CELLS_PER_SIDE;
    let in_patch = |cell: &CellCoord| {
        (-patch_cells / 2..patch_cells / 2).contains(&cell.x)
            && (-patch_cells / 2..patch_cells / 2).contains(&cell.z)
    };
    let started = Instant::now();
    let placed: Vec<_> = field
        .cells()
        .filter(in_patch)
        .flat_map(|cell| field.place_cell(cell))
        .collect();
    let place_time = started.elapsed();
    let pieces: usize = placed.iter().map(|set| set.instances.len()).sum();
    writeln!(
        out,
        "256 m x 256 m patch of the same field: {pieces} pieces placed in {place_time:?}"
    )
    .expect("write stdout");
}

//! Times scatter placement: the cell index build on a 2 km x 2 km grass plane, and index
//! build plus `place_all` on a 256 m x 256 m patch of it, both at 4 pieces per m².
//!
//! Run with `cargo run --release -p moho_level --example scatter_place_time`.

use std::io::Write;
use std::time::Instant;

use glam::Vec3;
use moho_core::content::{ContentRoots, load_kind};
use moho_level::{ScatterField, ScatterRule, ScatterSurface};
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

    let patch = plane(256.0);
    let started = Instant::now();
    let field = ScatterField::new([surface(&patch)], rules.iter(), 7, 1.0);
    let built = started.elapsed();
    let placed = field.place_all();
    let total = started.elapsed();
    let pieces: usize = placed.iter().map(|set| set.instances.len()).sum();
    let centre = placed
        .iter()
        .flat_map(|set| set.instances.iter())
        .fold(Vec3::ZERO, |sum, piece| sum + piece.position)
        / pieces as f32;
    writeln!(
        out,
        "256 m patch: {pieces} pieces (mean position {centre}); new {built:?}, \
         new + place_all {total:?}"
    )
    .expect("write stdout");
}

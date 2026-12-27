use super::*;
use moho_core::content::{ContentRoots, Definitions, load_kind};
use moho_render_api::WorldMesh;

fn grass_quad() -> WorldMesh {
    let corners = vec![
        [0.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [20.0, 0.0, 20.0],
        [0.0, 0.0, 20.0],
    ];
    let n = corners.len();
    WorldMesh::new(
        corners,
        vec![[0.0, 1.0, 0.0]; n],
        vec![1.0; n],
        vec![[1.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        vec![0, 2, 1, 0, 3, 2],
    )
    .expect("fixture mesh is well formed")
}

fn meadow() -> Definitions<ScatterRule> {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(
        dir.path().join("scatter.toml"),
        "[meadow]\nmaterial = \"grass\"\ndensity = 4.0\npieces = [{ model = \"scatter/meadow.glb\" }]\n",
    )
    .expect("write scatter.toml");
    let roots = ContentRoots::base(dir.path()).expect("root exists");
    load_kind::<ScatterRule>(&roots, "scatter").expect("rules load")
}

fn placed_with(scale: f32) -> Vec<PieceSet> {
    let mesh = grass_quad();
    let rules = meadow();
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &mesh,
        material: "grass",
    }];
    ScatterField::new(surfaces, rules.iter(), 7, scale).place_all()
}

fn count(sets: &[PieceSet]) -> usize {
    sets.iter().map(|set| set.instances.len()).sum()
}

#[test]
fn an_infinite_density_scale_places_what_the_maximum_scale_places() {
    let capped = placed_with(MAX_DENSITY_SCALE);

    // The maximum scale is 8, the rule places 4 per m², the quad is 20 m x 20 m.
    assert_eq!(count(&capped), 8 * 4 * 20 * 20);
    assert_eq!(placed_with(f32::INFINITY), capped);
}

#[test]
fn nan_zero_and_negative_density_scales_place_nothing() {
    // -0.1 is there because a fractional piece count still places pieces without a
    // sign check, whereas at -1 every expected count on this quad at 4 per m² is a
    // whole number, so a missing check would go unnoticed.
    for scale in [f32::NAN, 0.0, -0.1, -1.0, f32::NEG_INFINITY] {
        assert_eq!(count(&placed_with(scale)), 0, "scale {scale}");
    }
}

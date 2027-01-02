//! `ScatterField::kept_clear_of`: a piece is left out when a solid of the level would cut it.

use super::bake::ScatterBake;
use super::*;
use crate::{Level, LevelHash, LevelMesh, MeshPaint};
use moho_core::content::{ContentRoots, Definitions, load_kind};
use proptest::prelude::*;

/// The height of the test piece above its foot, at scale 1.
const PIECE_HEIGHT: f32 = 0.4;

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
    .expect("fixture mesh is well formed")
}

/// A flat upward-facing quad at `y` over `min..max` on X and Z.
fn flat_quad(min: (f32, f32), max: (f32, f32), y: f32) -> WorldMesh {
    mesh_of(
        vec![
            [min.0, y, min.1],
            [max.0, y, min.1],
            [max.0, y, max.1],
            [min.0, y, max.1],
        ],
        vec![0, 2, 1, 0, 3, 2],
    )
}

/// The same quad facing down.
fn flat_quad_facing_down(min: (f32, f32), max: (f32, f32), y: f32) -> WorldMesh {
    mesh_of(
        vec![
            [min.0, y, min.1],
            [max.0, y, min.1],
            [max.0, y, max.1],
            [min.0, y, max.1],
        ],
        vec![0, 1, 2, 0, 2, 3],
    )
}

/// A closed box with outward-facing triangles.
fn box_mesh(min: Vec3, max: Vec3) -> WorldMesh {
    mesh_of(
        vec![
            [min.x, min.y, min.z],
            [max.x, min.y, min.z],
            [max.x, max.y, min.z],
            [min.x, max.y, min.z],
            [min.x, min.y, max.z],
            [max.x, min.y, max.z],
            [max.x, max.y, max.z],
            [min.x, max.y, max.z],
        ],
        vec![
            0, 3, 2, 0, 2, 1, // -z
            4, 5, 6, 4, 6, 7, // +z
            0, 4, 7, 0, 7, 3, // -x
            1, 2, 6, 1, 6, 5, // +x
            0, 1, 5, 0, 5, 4, // -y
            3, 7, 6, 3, 6, 2, // +y
        ],
    )
}

fn meadow(density: f32, size: [f32; 2], interaction: &str) -> Definitions<ScatterRule> {
    let dir = tempfile::tempdir().expect("temp dir");
    let text = format!(
        "[meadow]\nmaterial = \"grass\"\ndensity = {density:?}\nsize = [{:?}, {:?}]\n\
         interaction = \"{interaction}\"\npieces = [{{ model = \"scatter/meadow.glb\" }}]\n",
        size[0], size[1]
    );
    std::fs::write(dir.path().join("scatter.toml"), text).expect("write scatter.toml");
    let roots = ContentRoots::base(dir.path()).expect("root exists");
    load_kind::<ScatterRule>(&roots, "scatter").expect("the rule loads")
}

fn grass_field(ground: &WorldMesh, rules: &Definitions<ScatterRule>) -> ScatterField {
    ScatterField::new(
        [ScatterSurface {
            key: 0,
            mesh: ground,
            material: "grass",
        }],
        rules.iter(),
        7,
        1.0,
    )
}

fn piece_height(_rule: &str, _piece: usize) -> f32 {
    PIECE_HEIGHT
}

/// `sets` without the instances `is_cut` names, and without the sets that leaves empty.
fn without(sets: &[PieceSet], is_cut: impl Fn(&ScatterInstance) -> bool) -> Vec<PieceSet> {
    sets.iter()
        .filter_map(|set| {
            let instances: Vec<_> = set
                .instances
                .iter()
                .copied()
                .filter(|instance| !is_cut(instance))
                .collect();
            (!instances.is_empty()).then(|| PieceSet {
                rule: set.rule.clone(),
                piece: set.piece,
                instances,
            })
        })
        .collect()
}

fn count(sets: &[PieceSet]) -> usize {
    sets.iter().map(|set| set.instances.len()).sum()
}

/// Whether the instance stands within the footprint `min..max` on X and Z.
fn under(instance: &ScatterInstance, min: (f32, f32), max: (f32, f32)) -> bool {
    let at = instance.position;
    at.x > min.0 && at.x < max.0 && at.z > min.1 && at.z < max.1
}

const GROUND: ((f32, f32), (f32, f32)) = ((-8.0, -8.0), (48.0, 48.0));
const FOOTPRINT: ((f32, f32), (f32, f32)) = ((10.0, 10.0), (22.0, 20.0));

fn ground() -> WorldMesh {
    flat_quad(GROUND.0, GROUND.1, 0.0)
}

#[test]
fn a_floor_over_the_grass_removes_exactly_the_pieces_under_it() {
    let rules = meadow(4.0, [0.5, 1.5], "none");
    let ground = ground();
    let floor = box_mesh(
        Vec3::new(FOOTPRINT.0.0, -0.5, FOOTPRINT.0.1),
        Vec3::new(FOOTPRINT.1.0, 0.3, FOOTPRINT.1.1),
    );
    let baseline = grass_field(&ground, &rules).place_all();
    // A 0.3 m floor cuts the pieces taller than that: those placed above scale 0.75.
    let cut = |instance: &ScatterInstance| {
        under(instance, FOOTPRINT.0, FOOTPRINT.1) && PIECE_HEIGHT * instance.scale > 0.3
    };
    let expected = without(&baseline, cut);
    assert!(
        count(&baseline) - count(&expected) > 100,
        "the fixture cuts too few pieces to show anything"
    );
    assert!(
        count(&expected) > 1000,
        "the fixture leaves too few pieces outside the floor"
    );

    let kept = grass_field(&ground, &rules)
        .kept_clear_of([&ground, &floor], piece_height)
        .place_all();

    assert_eq!(kept, expected);
}

#[test]
fn a_bridge_keeps_the_pieces_under_it() {
    let rules = meadow(4.0, [0.5, 1.5], "none");
    let ground = ground();
    let bridge = box_mesh(
        Vec3::new(FOOTPRINT.0.0, 3.0, FOOTPRINT.0.1),
        Vec3::new(FOOTPRINT.1.0, 3.5, FOOTPRINT.1.1),
    );
    let baseline = grass_field(&ground, &rules).place_all();
    assert!(
        baseline
            .iter()
            .flat_map(|set| &set.instances)
            .any(|instance| under(instance, FOOTPRINT.0, FOOTPRINT.1)),
        "no piece stands under the bridge"
    );

    let kept = grass_field(&ground, &rules)
        .kept_clear_of([&ground, &bridge], piece_height)
        .place_all();

    assert_eq!(kept, baseline);
}

/// How many pieces stand under a slab whose underside is `height` above the ground, before
/// and after the field is kept clear of it, for pieces placed at `size`.
fn under_a_slab(size: f32, height: f32) -> (usize, usize) {
    let rules = meadow(4.0, [size, size], "none");
    let ground = ground();
    let slab = box_mesh(
        Vec3::new(FOOTPRINT.0.0, height, FOOTPRINT.0.1),
        Vec3::new(FOOTPRINT.1.0, height + 0.1, FOOTPRINT.1.1),
    );
    let in_footprint = |sets: &[PieceSet]| {
        sets.iter()
            .flat_map(|set| &set.instances)
            .filter(|instance| under(instance, FOOTPRINT.0, FOOTPRINT.1))
            .count()
    };
    let before = in_footprint(&grass_field(&ground, &rules).place_all());
    let after = in_footprint(
        &grass_field(&ground, &rules)
            .kept_clear_of([&ground, &slab], piece_height)
            .place_all(),
    );
    (before, after)
}

#[test]
fn only_a_slab_lower_than_the_piece_at_its_placed_size_cuts_it() {
    // A 0.4 m plant at scale 1, then at scale 2 (0.8 m tall).
    let rows = [
        (1.0, 0.3, true),
        (1.0, 0.5, false),
        (2.0, 0.7, true),
        (2.0, 0.9, false),
    ];

    for (size, height, cuts) in rows {
        let (before, after) = under_a_slab(size, height);

        assert!(before > 100, "size {size}: too few pieces under the slab");
        if cuts {
            assert_eq!(after, 0, "size {size}, slab at {height} m leaves pieces");
        } else {
            assert_eq!(after, before, "size {size}, slab at {height} m cuts pieces");
        }
    }
}

#[test]
fn a_floor_whose_underside_is_buried_still_cuts() {
    let rules = meadow(4.0, [1.0, 1.0], "none");
    let ground = ground();
    let baseline = grass_field(&ground, &rules).place_all();
    let expected = without(&baseline, |instance| {
        under(instance, FOOTPRINT.0, FOOTPRINT.1)
    });
    assert!(count(&baseline) - count(&expected) > 100);
    let buried_box = box_mesh(
        Vec3::new(FOOTPRINT.0.0, -1.0, FOOTPRINT.0.1),
        Vec3::new(FOOTPRINT.1.0, 0.2, FOOTPRINT.1.1),
    );
    let top_face_up = flat_quad(FOOTPRINT.0, FOOTPRINT.1, 0.2);
    let top_face_down = flat_quad_facing_down(FOOTPRINT.0, FOOTPRINT.1, 0.2);

    for floor in [&buried_box, &top_face_up, &top_face_down] {
        let kept = grass_field(&ground, &rules)
            .kept_clear_of([&ground, floor], piece_height)
            .place_all();

        assert_eq!(kept, expected);
    }
}

/// Hills and cliffs: a grid of `n` x `n` vertices `spacing` apart from `origin`, with the
/// given heights, facing up.
fn heightfield(origin: (f32, f32), spacing: f32, side: usize, heights: &[f32]) -> WorldMesh {
    let positions: Vec<[f32; 3]> = (0..side * side)
        .map(|vertex| {
            let (col, row) = (vertex % side, vertex / side);
            [
                origin.0 + col as f32 * spacing,
                heights[vertex],
                origin.1 + row as f32 * spacing,
            ]
        })
        .collect();
    let mut indices = Vec::new();
    for row in 0..side - 1 {
        for col in 0..side - 1 {
            let near = (row * side + col) as u32;
            let (near_right, far) = (near + 1, near + side as u32);
            let far_right = far + 1;
            indices.extend([near, far_right, near_right, near, far, far_right]);
        }
    }
    mesh_of(positions, indices)
}

const GRID: usize = 6;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn proptest_ground_alone_cuts_nothing(
        x in -4000.0_f32..4000.0,
        z in -4000.0_f32..4000.0,
        spacing in 1.0_f32..8.0,
        heights in prop::collection::vec(-20.0_f32..20.0, GRID * GRID),
        seed in any::<u64>(),
    ) {
        let rules = meadow(2.0, [0.5, 1.5], "none");
        let ground = heightfield((x, z), spacing, GRID, &heights);
        let surfaces = || [ScatterSurface { key: 0, mesh: &ground, material: "grass" }];
        let baseline = ScatterField::new(surfaces(), rules.iter(), seed, 1.0).place_all();
        prop_assume!(count(&baseline) > 0);

        let kept = ScatterField::new(surfaces(), rules.iter(), seed, 1.0)
            .kept_clear_of([&ground], piece_height)
            .place_all();

        prop_assert_eq!(kept, baseline);
    }
}

/// The lowest height above `foot` at which a vertical line up from it crosses a triangle of
/// `mesh` (either side, edges counting), if any. Near-vertical triangles are ignored.
fn lowest_crossing(mesh: &WorldMesh, foot: Vec3) -> Option<f64> {
    let positions = mesh.positions();
    let mut lowest: Option<f64> = None;
    for corners in mesh.indices().as_chunks::<3>().0 {
        let [a, b, c] = corners.map(|i| Vec3::from(positions[i as usize]).as_dvec3());
        let normal = (b - a).cross(c - a);
        if normal.y.abs() / normal.length() < 1.0_f64.to_radians().sin() {
            continue;
        }
        let (px, pz) = (f64::from(foot.x), f64::from(foot.z));
        let side =
            |p: glam::DVec3, q: glam::DVec3| (q.x - p.x) * (pz - p.z) - (q.z - p.z) * (px - p.x);
        let signs = [side(a, b), side(b, c), side(c, a)];
        let inside = signs.iter().all(|s| *s >= 0.0) || signs.iter().all(|s| *s <= 0.0);
        if !inside {
            continue;
        }
        let y = a.y - (normal.x * (px - a.x) + normal.z * (pz - a.z)) / normal.y;
        let rise = y - f64::from(foot.y);
        if rise > 0.0 {
            lowest = Some(lowest.map_or(rise, |low| low.min(rise)));
        }
    }
    lowest
}

fn a_box() -> impl Strategy<Value = (Vec3, Vec3)> {
    (
        -40.0_f32..40.0,
        -40.0_f32..40.0,
        1.0_f32..30.0,
        1.0_f32..30.0,
        0.05_f32..1.0,
        0.05_f32..1.0,
    )
        .prop_map(|(x, z, width, depth, low, thickness)| {
            (
                Vec3::new(x, low, z),
                Vec3::new(x + width, low + thickness, z + depth),
            )
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn proptest_cells_agree_with_a_search_of_every_triangle(
        boxes in prop::collection::vec(a_box(), 1..4),
        seed in any::<u64>(),
    ) {
        let rules = meadow(2.0, [0.5, 1.5], "none");
        let ground = flat_quad((-48.0, -48.0), (48.0, 48.0), 0.0);
        let solids: Vec<WorldMesh> = boxes.iter().map(|&(min, max)| box_mesh(min, max)).collect();
        let field = || {
            ScatterField::new(
                [ScatterSurface { key: 0, mesh: &ground, material: "grass" }],
                rules.iter(),
                seed,
                1.0,
            )
        };
        let baseline = field().place_all();
        let expected = without(&baseline, |instance| {
            let reach = f64::from(PIECE_HEIGHT * instance.scale);
            solids
                .iter()
                .filter_map(|solid| lowest_crossing(solid, instance.position))
                .any(|rise| rise < reach)
        });

        let kept = field().kept_clear_of(&solids, piece_height).place_all();

        prop_assert_eq!(kept, expected);
    }
}

#[test]
fn a_bake_keeps_the_pieces_under_a_floor() {
    let rules = meadow(4.0, [1.0, 1.0], "solid");
    let floor = box_mesh(
        Vec3::new(FOOTPRINT.0.0, -0.5, FOOTPRINT.0.1),
        Vec3::new(FOOTPRINT.1.0, 0.2, FOOTPRINT.1.1),
    );
    let level = |with_floor: bool| {
        let mut meshes = vec![LevelMesh {
            mesh: ground(),
            material: Some("grass".to_owned()),
            paint: MeshPaint::Unpainted,
        }];
        if with_floor {
            meshes.push(LevelMesh {
                mesh: floor.clone(),
                material: Some("floor".to_owned()),
                paint: MeshPaint::Unpainted,
            });
        }
        Level {
            meshes,
            markers: Vec::new(),
            scatter: None,
        }
    };
    let bake = |with_floor: bool| {
        ScatterBake::bake(
            &level(with_floor),
            LevelHash::from_bytes([0; 32]),
            &rules.iter().collect::<Vec<_>>(),
            3,
        )
        .expect("the bake places")
    };

    let (with, without) = (bake(true), bake(false));

    assert!(
        with.pieces
            .iter()
            .any(|piece| under_piece(piece, FOOTPRINT.0, FOOTPRINT.1)),
        "the bake places nothing under the floor"
    );
    assert_eq!(with.pieces, without.pieces);
}

fn under_piece(piece: &bake::BakedPiece, min: (f32, f32), max: (f32, f32)) -> bool {
    let at = piece.position;
    at.x > min.0 && at.x < max.0 && at.z > min.1 && at.z < max.1
}

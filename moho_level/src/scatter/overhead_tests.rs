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

    assert_eq!(
        (count(&baseline) - count(&kept), count(&kept)),
        (count(&baseline) - count(&expected), count(&expected)),
        "pieces cut and kept"
    );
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

/// The pieces of pieces placed at `size` before, and after the field is kept clear of a slab
/// whose underside is `height` above the ground.
fn around_a_slab(size: f32, height: f32) -> (Vec<PieceSet>, Vec<PieceSet>) {
    let rules = meadow(4.0, [size, size], "none");
    let ground = ground();
    let slab = box_mesh(
        Vec3::new(FOOTPRINT.0.0, height, FOOTPRINT.0.1),
        Vec3::new(FOOTPRINT.1.0, height + 0.1, FOOTPRINT.1.1),
    );
    let before = grass_field(&ground, &rules).place_all();
    let after = grass_field(&ground, &rules)
        .kept_clear_of([&ground, &slab], piece_height)
        .place_all();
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
        let row = format!("size {size}, slab at {height} m");
        let (before, after) = around_a_slab(size, height);
        let expected = if cuts {
            without(&before, |instance| {
                under(instance, FOOTPRINT.0, FOOTPRINT.1)
            })
        } else {
            before.clone()
        };

        assert!(
            count(&before) - count(&without(&before, |i| under(i, FOOTPRINT.0, FOOTPRINT.1))) > 100,
            "{row}: too few pieces under the slab"
        );
        assert_eq!(after, expected, "{row}: wrong pieces left");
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
    let floors = [
        (
            "an up-facing quad (its back to the grass)",
            flat_quad(FOOTPRINT.0, FOOTPRINT.1, 0.2),
        ),
        (
            "a down-facing quad (its front to the grass)",
            flat_quad_facing_down(FOOTPRINT.0, FOOTPRINT.1, 0.2),
        ),
    ];

    for (name, floor) in &floors {
        let kept = grass_field(&ground, &rules)
            .kept_clear_of([&ground, floor], piece_height)
            .place_all();

        assert_eq!(kept, expected, "{name}: wrong pieces left");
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
        let reach = |instance: &ScatterInstance| f64::from(PIECE_HEIGHT * instance.scale);
        let cut = |instance: &ScatterInstance| {
            solids
                .iter()
                .filter_map(|solid| lowest_crossing(solid, instance.position))
                .any(|rise| rise < reach(instance))
        };
        // Pieces on a box's edge or seam, or whose top is within rounding of a face, may
        // fall either way; neither side is asked to agree on them.
        let tied = |instance: &ScatterInstance| {
            let near_a_box_line = boxes.iter().any(|&(min, max)| near_box_lines(instance.position, min, max));
            near_a_box_line
                || solids
                    .iter()
                    .filter_map(|solid| lowest_crossing(solid, instance.position))
                    .any(|rise| (rise - reach(instance)).abs() < 1e-4)
        };
        let expected = without(&baseline, |instance| tied(instance) || cut(instance));

        let kept = field().kept_clear_of(&solids, piece_height).place_all();

        prop_assert_eq!(without(&kept, tied), expected);
    }
}

/// Whether `at` lies within a millimetre of an edge of the box's footprint or of the seam
/// between the two triangles of its top and bottom faces.
fn near_box_lines(at: Vec3, min: Vec3, max: Vec3) -> bool {
    const MARGIN: f32 = 1e-3;
    let (width, depth) = (max.x - min.x, max.z - min.z);
    let inside_x = at.x > min.x - MARGIN && at.x < max.x + MARGIN;
    let inside_z = at.z > min.z - MARGIN && at.z < max.z + MARGIN;
    let on_x_edge = ((at.x - min.x).abs() < MARGIN || (at.x - max.x).abs() < MARGIN) && inside_z;
    let on_z_edge = ((at.z - min.z).abs() < MARGIN || (at.z - max.z).abs() < MARGIN) && inside_x;
    let seam = ((at.x - min.x) * depth - (at.z - min.z) * width).abs() / width.hypot(depth);
    on_x_edge || on_z_edge || (inside_x && inside_z && seam < MARGIN)
}

/// A quad over `min..max` on X and Z whose height is `slope * z + y`, facing up.
fn sloped_quad(min: (f32, f32), max: (f32, f32), slope: f32, y: f32) -> WorldMesh {
    let at = |x: f32, z: f32| [x, slope * z + y, z];
    mesh_of(
        vec![
            at(min.0, min.1),
            at(max.0, min.1),
            at(max.0, max.1),
            at(min.0, max.1),
        ],
        vec![0, 2, 1, 0, 3, 2],
    )
}

/// `sets` without the instances `is_cut` names for their set.
fn without_per_set(
    sets: &[PieceSet],
    is_cut: impl Fn(&PieceSet, &ScatterInstance) -> bool,
) -> Vec<PieceSet> {
    sets.iter()
        .filter_map(|set| {
            let instances: Vec<_> = set
                .instances
                .iter()
                .copied()
                .filter(|instance| !is_cut(set, instance))
                .collect();
            (!instances.is_empty()).then(|| PieceSet {
                rule: set.rule.clone(),
                piece: set.piece,
                instances,
            })
        })
        .collect()
}

fn rules_from(text: &str) -> Definitions<ScatterRule> {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("scatter.toml"), text).expect("write scatter.toml");
    let roots = ContentRoots::base(dir.path()).expect("root exists");
    load_kind::<ScatterRule>(&roots, "scatter").expect("the rules load")
}

/// A 0.4 m thick slab over the footprint with its underside at 0.4 m.
fn slab_at_the_plant_height() -> WorldMesh {
    box_mesh(
        Vec3::new(FOOTPRINT.0.0, 0.4, FOOTPRINT.0.1),
        Vec3::new(FOOTPRINT.1.0, 0.8, FOOTPRINT.1.1),
    )
}

#[test]
fn height_is_asked_per_piece_of_a_rule() {
    let rules = rules_from(
        "[meadow]\nmaterial = \"grass\"\ndensity = 4.0\n\
         pieces = [{ model = \"scatter/low.glb\" }, { model = \"scatter/tall.glb\" }]\n",
    );
    let ground = ground();
    let slab = slab_at_the_plant_height();
    let heights = [0.2, 0.6];
    let baseline = grass_field(&ground, &rules).place_all();
    let expected = without_per_set(&baseline, |set, instance| {
        set.piece == 1 && under(instance, FOOTPRINT.0, FOOTPRINT.1)
    });
    assert_eq!(baseline.len(), 2, "both pieces are placed");

    let kept = grass_field(&ground, &rules)
        .kept_clear_of([&ground, &slab], |_, piece| heights[piece])
        .place_all();

    assert_eq!(
        (count(&baseline) - count(&kept), kept.len()),
        (count(&baseline) - count(&expected), 2),
        "only the taller piece is cut"
    );
    assert_eq!(kept, expected);
}

#[test]
fn height_is_asked_per_rule() {
    let rules = rules_from(
        "[low]\nmaterial = \"grass\"\ndensity = 4.0\npieces = [{ model = \"scatter/low.glb\" }]\n\
         [tall]\nmaterial = \"grass\"\ndensity = 4.0\npieces = [{ model = \"scatter/tall.glb\" }]\n",
    );
    let ground = ground();
    let slab = slab_at_the_plant_height();
    let baseline = grass_field(&ground, &rules).place_all();
    let expected = without_per_set(&baseline, |set, instance| {
        set.rule == "tall" && under(instance, FOOTPRINT.0, FOOTPRINT.1)
    });

    let kept = grass_field(&ground, &rules)
        .kept_clear_of(
            [&ground, &slab],
            |rule, _| {
                if rule == "tall" { 0.6 } else { 0.2 }
            },
        )
        .place_all();

    assert_eq!(
        (count(&baseline) - count(&kept), kept.len()),
        (count(&baseline) - count(&expected), 2),
        "only the taller rule's pieces are cut"
    );
    assert_eq!(kept, expected);
}

#[test]
fn a_raised_slab_in_the_same_mesh_as_the_ground_still_cuts() {
    let rules = meadow(4.0, [1.0, 1.0], "none");
    let ground = ground();
    let slab = flat_quad(FOOTPRINT.0, FOOTPRINT.1, 0.2);
    let one_mesh = {
        let (mut positions, mut indices) = (ground.positions().to_vec(), ground.indices().to_vec());
        let offset = positions.len() as u32;
        positions.extend_from_slice(slab.positions());
        indices.extend(slab.indices().iter().map(|index| index + offset));
        mesh_of(positions, indices)
    };
    let field = || grass_field(&one_mesh, &rules);
    let baseline = field().place_all();
    let on_the_ground = |instance: &ScatterInstance| instance.position.y < 0.1;
    let expected = without(&baseline, |instance| {
        on_the_ground(instance) && under(instance, FOOTPRINT.0, FOOTPRINT.1)
    });
    let on_the_slab = baseline
        .iter()
        .flat_map(|set| &set.instances)
        .filter(|instance| !on_the_ground(instance))
        .count();
    assert!(on_the_slab > 100, "the slab grows no grass of its own");

    let kept = field().kept_clear_of([&one_mesh], piece_height).place_all();

    assert_eq!(
        (count(&baseline) - count(&kept), count(&kept)),
        (count(&baseline) - count(&expected), count(&expected)),
        "pieces cut and kept"
    );
    assert_eq!(kept, expected);
}

#[test]
fn a_slab_laid_on_flat_ground_cuts_only_from_a_centimetre_up() {
    let rules = meadow(4.0, [1.0, 1.0], "none");
    let ground = ground();
    let baseline = grass_field(&ground, &rules).place_all();
    let under_it = without(&baseline, |instance| {
        under(instance, FOOTPRINT.0, FOOTPRINT.1)
    });
    assert!(count(&baseline) - count(&under_it) > 100);
    let rows = [(0.002, &baseline), (0.01, &under_it)];

    for (height, expected) in rows {
        let slab = flat_quad(FOOTPRINT.0, FOOTPRINT.1, height);

        let kept = grass_field(&ground, &rules)
            .kept_clear_of([&ground, &slab], piece_height)
            .place_all();

        assert_eq!(&kept, expected, "slab {height} m above flat ground");
    }
}

#[test]
fn a_slab_over_sloped_ground_is_judged_square_to_itself_not_straight_up() {
    let rules = meadow(4.0, [1.0, 1.0], "none");
    // Rising 1 m per metre, 45 degrees: 5 mm square to the slab is about 7.07 mm straight up.
    let ground = sloped_quad((-8.0, -8.0), (48.0, 48.0), 1.0, 0.0);
    let baseline = grass_field(&ground, &rules).place_all();
    let under_it = without(&baseline, |instance| {
        under(instance, FOOTPRINT.0, FOOTPRINT.1)
    });
    assert!(count(&baseline) - count(&under_it) > 100);
    let rows = [(0.006, &baseline), (0.008, &under_it), (0.03, &under_it)];

    for (rise, expected) in rows {
        let slab = sloped_quad(FOOTPRINT.0, FOOTPRINT.1, 1.0, rise);

        let kept = grass_field(&ground, &rules)
            .kept_clear_of([&ground, &slab], piece_height)
            .place_all();

        assert_eq!(&kept, expected, "slab {rise} m straight above the slope");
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

#[test]
fn solids_with_no_area_or_no_finite_corner_cut_nothing_and_harm_nothing() {
    let rules = meadow(4.0, [1.0, 1.0], "none");
    let ground = ground();
    let (min, max) = FOOTPRINT;
    let real_slab = flat_quad((min.0, min.1), (min.0 + 4.0, min.1 + 4.0), 0.2);
    let collinear = mesh_of(
        vec![
            [min.0, 0.2, min.1],
            [max.0, 0.2, max.1 - 5.0],
            [(min.0 + max.0) / 2.0, 0.2, (min.1 + max.1 - 5.0) / 2.0],
        ],
        vec![0, 1, 2],
    );
    let a_point = mesh_of(vec![[15.0, 0.2, 15.0]; 3], vec![0, 1, 2]);
    let not_a_number = mesh_of(
        vec![
            [f32::NAN, 0.2, min.1],
            [max.0, 0.2, min.1],
            [max.0, 0.2, max.1],
        ],
        vec![0, 1, 2],
    );
    let infinite = mesh_of(
        vec![
            [min.0, f32::INFINITY, min.1],
            [max.0, 0.2, min.1],
            [max.0, 0.2, max.1],
        ],
        vec![0, 1, 2],
    );
    let baseline = grass_field(&ground, &rules).place_all();
    let under_the_real_slab = (min, (min.0 + 4.0, min.1 + 4.0));
    let expected = without(&baseline, |instance| {
        under(instance, under_the_real_slab.0, under_the_real_slab.1)
    });
    assert!(count(&baseline) - count(&expected) > 20);

    let kept = grass_field(&ground, &rules)
        .kept_clear_of(
            [
                &ground,
                &collinear,
                &a_point,
                &not_a_number,
                &infinite,
                &real_slab,
            ],
            piece_height,
        )
        .place_all();

    assert_eq!(kept, expected);
}

#[test]
fn a_slab_whose_edge_is_a_cell_border_cuts_under_it_and_nothing_across_it() {
    let rules = meadow(4.0, [1.0, 1.0], "none");
    let ground = flat_quad((-48.0, -48.0), (48.0, 48.0), 0.0);
    let baseline = grass_field(&ground, &rules).place_all();
    // Footprints on the borders x = 16 and z = -16 (negative cells), alone in a cell or
    // spilling over a border.
    let footprints = [
        ("two cells, edges on borders", (16.0, -32.0), (32.0, -16.0)),
        ("beside a border at x = 16", (16.0, -47.0), (24.0, -33.0)),
        (
            "right on the border of one cell",
            (16.0, -20.0),
            (20.0, -16.0),
        ),
        ("well inside one cell", (17.0, -19.0), (19.0, -17.0)),
        ("across the origin cells", (-16.0, -16.0), (16.0, 16.0)),
    ];

    for (name, min, max) in footprints {
        let slab = flat_quad(min, max, 0.2);
        let expected = without(&baseline, |instance| under(instance, min, max));
        assert!(
            count(&baseline) > count(&expected),
            "{name}: no pieces under"
        );

        let kept = grass_field(&ground, &rules)
            .kept_clear_of([&ground, &slab], piece_height)
            .place_all();

        assert_eq!(kept, expected, "{name}: wrong pieces left");
    }
}

#[test]
fn a_piece_height_of_nothing_sensible_is_never_cut() {
    let rules = meadow(4.0, [0.5, 1.5], "none");
    let ground = ground();
    let slab = flat_quad(FOOTPRINT.0, FOOTPRINT.1, 0.05);
    let baseline = grass_field(&ground, &rules).place_all();
    assert!(
        baseline
            .iter()
            .flat_map(|set| &set.instances)
            .any(|instance| under(instance, FOOTPRINT.0, FOOTPRINT.1))
    );
    let heights = [
        ("zero", 0.0),
        ("negative", -1.0),
        ("not a number", f32::NAN),
        ("minus infinity", f32::NEG_INFINITY),
    ];

    for (name, height) in heights {
        let kept = grass_field(&ground, &rules)
            .kept_clear_of([&ground, &slab], |_, _| height)
            .place_all();

        assert_eq!(kept, baseline, "a piece of height {name} was cut");
    }
}

#[test]
fn no_solids_leave_every_cell_as_a_field_without_the_call_places_it() {
    let rules = meadow(4.0, [0.5, 1.5], "none");
    let ground = ground();
    let plain = grass_field(&ground, &rules);
    let kept = grass_field(&ground, &rules).kept_clear_of(std::iter::empty(), piece_height);

    assert_eq!(kept.place_all(), plain.place_all());
    for cell in plain.cells() {
        assert_eq!(kept.place_cell(cell), plain.place_cell(cell), "{cell:?}");
    }
}

#[test]
fn a_solid_twenty_kilometres_wide_cuts_the_pieces_under_it_in_reasonable_time() {
    let rules = meadow(4.0, [1.0, 1.0], "none");
    let ground = flat_quad((6000.0, 6000.0), (6056.0, 6056.0), 0.0);
    let roof = flat_quad((5000.0, 5000.0), (25000.0, 25000.0), 0.2);
    let high_roof = flat_quad((5000.0, 5000.0), (25000.0, 25000.0), 3.0);
    let baseline = grass_field(&ground, &rules).place_all();
    assert!(count(&baseline) > 1000);

    let started = std::time::Instant::now();
    let cut = grass_field(&ground, &rules)
        .kept_clear_of([&roof], piece_height)
        .place_all();
    let kept = grass_field(&ground, &rules)
        .kept_clear_of([&high_roof], piece_height)
        .place_all();

    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "two 20 km solids took {:?}",
        started.elapsed()
    );
    assert_eq!(cut, Vec::new(), "pieces stand under a low 20 km roof");
    assert_eq!(kept, baseline, "a high 20 km roof cut pieces");
}

#[test]
fn a_near_vertical_triangle_is_skipped_or_cuts_correctly_never_by_chance() {
    let rules = meadow(100.0, [1.0, 1.0], "none");
    let ground = flat_quad((0.0, 0.0), (40.0, 40.0), 0.0);
    let baseline = grass_field(&ground, &rules).place_all();
    // A 12 m base along X at z = 10 and y = 0.1, leaning a horizontal `lean` over 50 m.
    let wall = |lean: f32| {
        mesh_of(
            vec![
                [10.0, 0.1, 10.0],
                [22.0, 0.1, 10.0],
                [16.0, 50.1, 10.0 + lean],
            ],
            vec![0, 1, 2],
        )
    };
    // Its upness is about lean / 50, against the limit of sin 1 degree = 0.01745. Square to
    // such a wall a foot is within 5 mm of it until it is far above the foot, so only a band
    // of the ground between 5 mm / upness and the piece's height cuts.
    let rows = [
        ("just under the limit", 0.85, true),
        ("just over it", 0.885, false),
        ("well over it", 2.5, false),
    ];

    for (name, lean, skipped) in rows {
        let wall = wall(lean);
        let upness = f64::from(lean) / f64::from(lean).hypot(50.0);
        let expected = if skipped {
            baseline.clone()
        } else {
            without(&baseline, |instance| {
                lowest_crossing(&wall, instance.position).is_some_and(|rise| {
                    rise < f64::from(PIECE_HEIGHT * instance.scale) && rise * upness > 0.005
                })
            })
        };
        assert!(
            skipped || count(&baseline) > count(&expected) || lean < 1.0,
            "{name}: the fixture cuts nothing"
        );

        let kept = grass_field(&ground, &rules)
            .kept_clear_of([&wall], piece_height)
            .place_all();

        assert_eq!(kept, expected, "{name}: wrong pieces left");
    }
}

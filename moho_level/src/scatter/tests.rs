use super::*;
use crate::{Level, LevelMarker, LevelMesh};
use glam::{Quat, Vec3};
use moho_core::content::{ContentError, ContentRoots, Definitions, load_kind};
use moho_physics::{HitTag, PhysicsWorld, RayQuery};
use moho_render_api::{WorldMesh, WorldMeshId};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const GRASS_Y: f32 = 0.0;
const STONE_Y: f32 = 0.5;

/// A flat quad whose corner is `origin`, `width` along +X and `depth` along +Z.
fn flat_quad(origin: Vec3, width: f32, depth: f32) -> WorldMesh {
    let corners = [
        [origin.x, origin.y, origin.z],
        [origin.x + width, origin.y, origin.z],
        [origin.x + width, origin.y, origin.z + depth],
        [origin.x, origin.y, origin.z + depth],
    ];
    mesh_of(corners.to_vec(), vec![0, 2, 1, 0, 3, 2])
}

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

/// A 20 m x 20 m grass quad beside a 20 m x 20 m stone quad; both straddle cell borders.
struct Fixture {
    grass: WorldMesh,
    stone: WorldMesh,
}

impl Fixture {
    fn new() -> Self {
        Self {
            grass: flat_quad(Vec3::new(-8.0, GRASS_Y, -8.0), 20.0, 20.0),
            stone: flat_quad(Vec3::new(12.0, STONE_Y, -8.0), 20.0, 20.0),
        }
    }

    fn surfaces(&self) -> Vec<ScatterSurface<'_>> {
        vec![
            ScatterSurface {
                key: 1,
                mesh: &self.grass,
                material: "grass",
            },
            ScatterSurface {
                key: 2,
                mesh: &self.stone,
                material: "stone",
            },
        ]
    }
}

fn rule_text(id: &str, material: &str, density: f32, interaction: Option<&str>) -> String {
    let interaction = interaction
        .map(|kind| format!("interaction = \"{kind}\"\n"))
        .unwrap_or_default();
    format!(
        "[{id}]\nmaterial = \"{material}\"\ndensity = {density:?}\n\
         pieces = [{{ model = \"scatter/{id}.glb\" }}]\n{interaction}"
    )
}

fn write_root(text: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("scatter.toml"), text).expect("write scatter.toml");
    dir
}

fn load_rules_from(root: &Path) -> Result<Definitions<ScatterRule>, ContentError> {
    let roots = ContentRoots::base(root).expect("root exists");
    load_kind::<ScatterRule>(&roots, "scatter")
}

fn rules(text: &str) -> Definitions<ScatterRule> {
    let dir = write_root(text);
    load_rules_from(dir.path()).expect("rules load")
}

fn load_error(text: &str) -> ContentError {
    let dir = write_root(text);
    load_rules_from(dir.path()).expect_err("rule is refused")
}

fn meadow(density: f32) -> Definitions<ScatterRule> {
    rules(&rule_text("meadow", "grass", density, None))
}

fn field_with_scale(
    fixture: &Fixture,
    rules: &Definitions<ScatterRule>,
    seed: u64,
    scale: f32,
) -> ScatterField {
    ScatterField::new(fixture.surfaces(), rules.iter(), seed, scale)
}

fn field(fixture: &Fixture, rules: &Definitions<ScatterRule>, seed: u64) -> ScatterField {
    field_with_scale(fixture, rules, seed, 1.0)
}

fn instances(sets: &[PieceSet]) -> Vec<ScatterInstance> {
    sets.iter()
        .flat_map(|set| set.instances.iter().copied())
        .collect()
}

fn count(sets: &[PieceSet]) -> usize {
    sets.iter().map(|set| set.instances.len()).sum()
}

/// A piece's exact bits, so sets of pieces sort and compare in `n log n`.
fn bits(piece: &ScatterInstance) -> [u32; 6] {
    let p = piece.position;
    [p.x, p.y, p.z, piece.yaw, piece.scale, piece.rank].map(f32::to_bits)
}

fn sorted_bits(pieces: &[ScatterInstance]) -> Vec<[u32; 6]> {
    let mut all: Vec<[u32; 6]> = pieces.iter().map(bits).collect();
    all.sort_unstable();
    all
}

fn cell_of(position: Vec3) -> CellCoord {
    CellCoord {
        x: (position.x / SCATTER_CELL_METRES).floor() as i32,
        z: (position.z / SCATTER_CELL_METRES).floor() as i32,
    }
}

fn inside_rect(position: Vec3, min: (f32, f32), max: (f32, f32)) -> bool {
    (min.0..=max.0).contains(&position.x) && (min.1..=max.1).contains(&position.z)
}

#[test]
fn pieces_lie_only_on_the_rules_material() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let field = field(&fixture, &rules, 7);

    let placed = instances(&field.place_all());

    assert!(!placed.is_empty(), "grass should receive pieces");
    for piece in &placed {
        let p = piece.position;
        assert!(
            inside_rect(p, (-8.0, -8.0), (12.0, 12.0)),
            "piece at {p} is outside the grass quad"
        );
        assert!(
            (p.y - GRASS_Y).abs() < 1e-4,
            "piece at {p} is off the grass plane"
        );
        assert!(
            !(p.x > 12.0 && p.x <= 32.0 && (-8.0..=12.0).contains(&p.z)),
            "piece at {p} lies on the stone quad"
        );
    }
}

#[test]
fn piece_count_is_within_ten_percent_of_density_times_area() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let field = field(&fixture, &rules, 7);

    let placed = count(&field.place_all());

    let expected = 4.0 * 20.0 * 20.0;
    assert!(
        (placed as f32 - expected).abs() <= expected * 0.10,
        "placed {placed}, expected {expected} +/- 10%"
    );
}

#[test]
fn density_scale_multiplies_every_rule() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let field = field_with_scale(&fixture, &rules, 7, 0.5);

    let placed = count(&field.place_all());

    let expected = 2.0 * 20.0 * 20.0;
    assert!(
        (placed as f32 - expected).abs() <= expected * 0.10,
        "placed {placed}, expected {expected} +/- 10%"
    );
}

#[test]
fn same_seed_places_identical_pieces() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let first = field(&fixture, &rules, 7);
    let second = field(&fixture, &rules, 7);

    let a = first.place_all();
    let b = second.place_all();

    assert!(count(&a) > 0, "the layout must not be empty");
    assert_eq!(a, b);
}

#[test]
fn different_seed_places_a_different_layout() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);

    let seven = field(&fixture, &rules, 7).place_all();
    let eight = field(&fixture, &rules, 8).place_all();

    assert!(count(&seven) > 0 && count(&eight) > 0);
    assert_ne!(seven, eight);
}

#[test]
fn instances_carry_yaw_scale_and_rank_in_range() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let field = field(&fixture, &rules, 7);

    let placed = instances(&field.place_all());

    assert!(!placed.is_empty());
    for piece in &placed {
        assert!(
            (0.0..std::f32::consts::TAU).contains(&piece.yaw),
            "yaw {}",
            piece.yaw
        );
        assert!(
            (piece.scale - 1.0).abs() < f32::EPSILON,
            "scale {}",
            piece.scale
        );
        assert!((0.0..1.0).contains(&piece.rank), "rank {}", piece.rank);
    }
    let yaws: Vec<f32> = placed.iter().map(|piece| piece.yaw).collect();
    let ranks: Vec<f32> = placed.iter().map(|piece| piece.rank).collect();
    assert!(
        yaws.iter().any(|&y| y > std::f32::consts::PI),
        "yaw never exceeds pi"
    );
    assert!(
        yaws.iter().any(|&y| y < std::f32::consts::PI),
        "yaw never below pi"
    );
    assert!(ranks.iter().any(|&r| r > 0.5) && ranks.iter().any(|&r| r < 0.5));
}

#[test]
fn place_all_merges_every_cell_per_rule_and_piece() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let field = field(&fixture, &rules, 7);

    let all = field.place_all();
    let per_cell: Vec<ScatterInstance> = field
        .cells()
        .flat_map(|cell| instances(&field.place_cell(cell)))
        .collect();

    assert_eq!(all.len(), 1, "one set for the one rule and piece");
    assert_eq!(all[0].rule, "meadow");
    assert_eq!(all[0].piece, 0);
    assert!(!per_cell.is_empty());
    assert_eq!(sorted_bits(&all[0].instances), sorted_bits(&per_cell));
}

#[test]
fn low_density_rounds_stochastically_instead_of_flooring() {
    let fixture = Fixture::new();
    let rules = meadow(0.001);
    let seeds = 4000_u64;

    let total: usize = (0..seeds)
        .map(|seed| {
            let placed = count(&field(&fixture, &rules, seed).place_all());
            // Each patch expects well under one piece, so places at most one; the grass quad
            // clips into at most eight patches (four cells, two triangles each).
            assert!(placed <= 8, "seed {seed} placed {placed}");
            placed
        })
        .sum();

    let mean = total as f32 / seeds as f32;
    let expected = 0.001 * 20.0 * 20.0;
    assert!(
        (mean - expected).abs() < 0.05,
        "mean count {mean}, expected {expected}"
    );
}

#[test]
fn a_sloped_quad_gets_pieces_on_its_plane_at_density_times_3d_area() {
    let tilt = 30.0_f32.to_radians();
    let (rise, run) = (20.0 * tilt.sin(), 20.0 * tilt.cos());
    let quad = mesh_of(
        vec![
            [3.0, 0.0, 5.0],
            [23.0, 0.0, 5.0],
            [23.0, rise, 5.0 + run],
            [3.0, rise, 5.0 + run],
        ],
        vec![0, 2, 1, 0, 3, 2],
    );
    let rules = meadow(4.0);
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &quad,
        material: "grass",
    }];

    let placed = instances(&ScatterField::new(surfaces, rules.iter(), 7, 1.0).place_all());

    let expected = 4.0 * 20.0 * 20.0;
    assert!(
        (placed.len() as f32 - expected).abs() <= expected * 0.10,
        "placed {}, expected {expected} +/- 10%",
        placed.len()
    );
    for piece in &placed {
        let on_plane = (piece.position.z - 5.0) * tilt.tan();
        assert!(
            (piece.position.y - on_plane).abs() < 1e-4,
            "piece at {} is off the sloped plane (y should be {on_plane})",
            piece.position
        );
    }
}

#[test]
fn a_steep_cell_places_at_density_times_its_whole_area() {
    // An 85° slope: one triangle covers cell (0, 0) whole, so the cell holds one patch of
    // 256 m² / cos 85°, about 2 937 m², which no cap may cut.
    let rise = 85.0_f32.to_radians().tan();
    let steep = mesh_of(
        vec![[0.0, 0.0, 0.0], [32.0, 0.0, 0.0], [0.0, 32.0 * rise, 32.0]],
        vec![0, 2, 1],
    );
    let rules = meadow(1.0);
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &steep,
        material: "grass",
    }];
    let field = ScatterField::new(surfaces, rules.iter(), 7, 1.0);

    let placed = count(&field.place_cell(CellCoord { x: 0, z: 0 })) as f64;

    let area = 256.0 * f64::from(rise).hypot(1.0);
    assert!(
        (placed - area).abs() <= 1.0,
        "placed {placed}, expected {area}"
    );
}

#[test]
fn pieces_spread_evenly_over_the_quad() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let placed = instances(&field(&fixture, &rules, 7).place_all());

    let mut quarters = [0_usize; 4];
    for piece in &placed {
        let index = usize::from(piece.position.x >= 2.0) + 2 * usize::from(piece.position.z >= 2.0);
        quarters[index] += 1;
    }

    for (index, &in_quarter) in quarters.iter().enumerate() {
        let share = in_quarter as f32 / placed.len() as f32;
        assert!(
            (share - 0.25).abs() <= 0.05,
            "quarter {index} holds {share} of the pieces: {quarters:?}"
        );
    }
}

#[test]
fn a_density_scale_of_zero_negative_or_nan_places_nothing() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);

    for scale in [0.0, -1.0, f32::NAN] {
        let field = field_with_scale(&fixture, &rules, 7, scale);

        assert!(field.place_all().is_empty(), "scale {scale} placed pieces");
    }
}

#[test]
fn adding_a_rule_keeps_the_other_rules_pieces() {
    let fixture = Fixture::new();
    let one = meadow(4.0);
    let both = rules(&format!(
        "{}{}",
        rule_text("meadow", "grass", 4.0, None),
        rule_text("pebbles", "stone", 2.0, None)
    ));

    let alone = field(&fixture, &one, 7).place_all();
    let with_second = field(&fixture, &both, 7).place_all();

    let meadow_alone = alone
        .iter()
        .find(|set| set.rule == "meadow")
        .expect("meadow");
    let meadow_with = with_second
        .iter()
        .find(|set| set.rule == "meadow")
        .expect("meadow");
    let pebbles = with_second
        .iter()
        .find(|set| set.rule == "pebbles")
        .expect("pebbles are placed");
    assert_eq!(meadow_alone, meadow_with);
    assert!(!pebbles.instances.is_empty());
    assert!(
        pebbles
            .instances
            .iter()
            .all(|p| (p.position.y - STONE_Y).abs() < 1e-4)
    );
}

#[test]
fn adding_a_surface_keeps_the_other_surfaces_pieces() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let far_grass = flat_quad(Vec3::new(100.0, 3.0, 100.0), 20.0, 20.0);
    let mut surfaces = fixture.surfaces();
    surfaces.push(ScatterSurface {
        key: 3,
        mesh: &far_grass,
        material: "grass",
    });

    let alone = instances(&field(&fixture, &rules, 7).place_all());
    let extended = instances(&ScatterField::new(surfaces, rules.iter(), 7, 1.0).place_all());

    assert!(!alone.is_empty());
    assert!(extended.len() > alone.len());
    let kept: BTreeSet<[u32; 6]> = extended.iter().map(bits).collect();
    for piece in &alone {
        assert!(kept.contains(&bits(piece)), "{piece:?} moved");
    }
}

#[test]
fn instance_transform_scales_then_yaws_then_translates() {
    let piece = ScatterInstance {
        position: Vec3::new(1.0, 2.0, 3.0),
        yaw: std::f32::consts::FRAC_PI_2,
        scale: 2.0,
        rank: 0.0,
    };

    let moved = piece.transform().transform_point3(Vec3::X);

    let expected = Vec3::new(1.0, 2.0, 3.0)
        + Quat::from_rotation_y(std::f32::consts::FRAC_PI_2) * Vec3::new(2.0, 0.0, 0.0);
    assert!((moved - expected).length() < 1e-5, "{moved} vs {expected}");
    assert!(
        (moved - Vec3::new(1.0, 2.0, 1.0)).length() < 1e-5,
        "{moved}"
    );
}

#[test]
fn no_rule_places_nothing() {
    let fixture = Fixture::new();
    let no_rules = ScatterField::new(fixture.surfaces(), std::iter::empty(), 7, 1.0);
    let unmatched = rules(&rule_text("sand", "sand", 4.0, None));
    let no_surface = field(&fixture, &unmatched, 7);

    assert!(no_rules.place_all().is_empty());
    assert_eq!(no_rules.cells().count(), 0);
    assert!(no_surface.place_all().is_empty());
    assert_eq!(no_surface.cells().count(), 0);
}

#[test]
fn a_gameplay_rule_places_nothing_at_run_time() {
    let fixture = Fixture::new();
    for kind in ["solid", "soft", "loose"] {
        let rules = rules(&rule_text("boulders", "grass", 4.0, Some(kind)));

        let field = field(&fixture, &rules, 7);

        assert!(field.place_all().is_empty(), "{kind} placed pieces");
        assert_eq!(
            field.skipped_rules().collect::<Vec<_>>(),
            ["boulders"],
            "{kind} is not reported as skipped"
        );
    }
}

#[test]
fn a_none_rule_beside_gameplay_rules_is_placed_and_the_others_listed_in_order() {
    let fixture = Fixture::new();
    let rules = rules(&format!(
        "{}{}{}",
        rule_text("zeta_solid", "grass", 4.0, Some("solid")),
        rule_text("meadow", "grass", 4.0, Some("none")),
        rule_text("alpha_loose", "stone", 4.0, Some("loose"))
    ));

    let unsorted = vec![
        ("zeta_solid", rules.get("zeta_solid").expect("zeta_solid")),
        ("meadow", rules.get("meadow").expect("meadow")),
        (
            "alpha_loose",
            rules.get("alpha_loose").expect("alpha_loose"),
        ),
    ];
    let field = ScatterField::new(fixture.surfaces(), unsorted, 7, 1.0);

    let placed = field.place_all();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].rule, "meadow");
    assert!(!placed[0].instances.is_empty());
    assert_eq!(
        field.skipped_rules().collect::<Vec<_>>(),
        ["alpha_loose", "zeta_solid"]
    );
}

#[test]
fn degenerate_and_vertical_triangles_place_nothing() {
    let zero_area = mesh_of(
        vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        vec![0, 1, 2],
    );
    let not_finite = mesh_of(
        vec![[0.0, 0.0, 0.0], [f32::NAN, 0.0, 5.0], [5.0, 0.0, 0.0]],
        vec![0, 1, 2],
    );
    let infinite = mesh_of(
        vec![[0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 5.0], [5.0, 0.0, 0.0]],
        vec![0, 1, 2],
    );
    let wall = mesh_of(
        vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        vec![0, 1, 2],
    );
    let nearly_vertical = mesh_of(
        vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.087]],
        vec![0, 1, 2],
    );
    let two_degrees_off_vertical = mesh_of(
        vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 9.9939, 0.349]],
        vec![0, 1, 2],
    );
    let good = flat_quad(Vec3::new(0.0, 0.0, 0.0), 10.0, 10.0);
    let rules = rules(&format!(
        "{}{}",
        rule_text("meadow", "grass", 4.0, None),
        rule_text("turf", "turf", 4.0, None)
    ));
    let bad = [
        ("zero area", zero_area),
        ("NaN vertex", not_finite),
        ("infinite vertex", infinite),
        ("vertical wall", wall),
        ("half a degree off vertical", nearly_vertical),
    ];

    for (name, mesh) in &bad {
        let surfaces = vec![
            ScatterSurface {
                key: 1,
                mesh,
                material: "grass",
            },
            ScatterSurface {
                key: 99,
                mesh: &good,
                material: "turf",
            },
        ];

        let placed = ScatterField::new(surfaces, rules.iter(), 7, 1.0).place_all();

        assert!(
            placed
                .iter()
                .all(|set| set.rule != "meadow" || set.instances.is_empty()),
            "{name} placed pieces"
        );
        let turf = placed.iter().find(|set| set.rule == "turf");
        assert!(
            turf.is_some_and(|set| !set.instances.is_empty()),
            "{name} stopped a good neighbour's pieces"
        );
    }

    let steep = vec![ScatterSurface {
        key: 1,
        mesh: &two_degrees_off_vertical,
        material: "grass",
    }];
    let placed = ScatterField::new(steep, rules.iter(), 7, 1.0).place_all();
    assert!(
        count(&placed) > 0,
        "a triangle two degrees off vertical must place pieces"
    );
}

#[test]
fn cells_are_ascending_and_only_where_the_rules_material_lies() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let field = field(&fixture, &rules, 7);

    let cells: Vec<CellCoord> = field.cells().collect();

    let expected = vec![
        CellCoord { x: -1, z: -1 },
        CellCoord { x: -1, z: 0 },
        CellCoord { x: 0, z: -1 },
        CellCoord { x: 0, z: 0 },
    ];
    assert_eq!(cells, expected);
}

#[test]
fn cell_bounds_cover_the_cells_pieces_and_are_none_elsewhere() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let field = field(&fixture, &rules, 7);

    let (min, max) = field
        .cell_bounds(CellCoord { x: 0, z: 0 })
        .expect("cell (0, 0) holds grass");
    assert!(
        (min - Vec3::new(0.0, 0.0, 0.0)).length() < 1e-4,
        "min {min}"
    );
    assert!(
        (max - Vec3::new(12.0, 0.0, 12.0)).length() < 1e-4,
        "max {max}"
    );
    assert_eq!(
        field.cell_bounds(CellCoord { x: 1, z: 0 }),
        None,
        "a cell holding only stone has no bounds"
    );
    for cell in field.cells() {
        let (min, max) = field.cell_bounds(cell).expect("cell has surfaces");
        for piece in instances(&field.place_cell(cell)) {
            let p = piece.position;
            assert!(
                p.cmpge(min - Vec3::splat(1e-4)).all() && p.cmple(max + Vec3::splat(1e-4)).all(),
                "{p} outside {min}..{max} of {cell:?}"
            );
        }
    }
    assert_eq!(field.cell_bounds(CellCoord { x: 5, z: 5 }), None);
    assert!(field.place_cell(CellCoord { x: 5, z: 5 }).is_empty());
}

proptest! {
    #[test]
    fn proptest_place_cell_is_the_same_alone_or_after_others(
        others in prop::collection::vec(any::<prop::sample::Index>(), 0..8),
        target in any::<prop::sample::Index>(),
        seed in any::<u64>(),
    ) {
        let fixture = Fixture::new();
        let rules = meadow(4.0);
        let shared = field(&fixture, &rules, seed);
        let cells: Vec<CellCoord> = shared.cells().collect();
        prop_assert!(!cells.is_empty());
        let wanted = cells[target.index(cells.len())];

        for other in &others {
            shared.place_cell(cells[other.index(cells.len())]);
        }
        let after_others = shared.place_cell(wanted);
        let alone = field(&fixture, &rules, seed).place_cell(wanted);

        prop_assert_eq!(after_others, alone);
    }

    #[test]
    fn proptest_every_piece_of_a_cell_lies_in_that_cell(
        seed in any::<u64>(),
        ox in -60.0f32..60.0,
        oz in -60.0f32..60.0,
        width in 5.0f32..45.0,
        depth in 5.0f32..45.0,
    ) {
        let quad = flat_quad(Vec3::new(ox, 1.0, oz), width, depth);
        let rules = meadow(4.0);
        let surfaces = vec![ScatterSurface { key: 1, mesh: &quad, material: "grass" }];
        let field = ScatterField::new(surfaces, rules.iter(), seed, 1.0);

        for cell in field.cells() {
            for piece in instances(&field.place_cell(cell)) {
                prop_assert_eq!(cell_of(piece.position), cell, "{:?}", piece);
            }
        }
    }

    #[test]
    fn proptest_count_over_a_quad_tracks_area_wherever_it_sits(
        seed in any::<u64>(),
        ox in -60.0f32..60.0,
        oz in -60.0f32..60.0,
        width in 5.0f32..45.0,
        depth in 5.0f32..45.0,
    ) {
        let quad = flat_quad(Vec3::new(ox, 0.0, oz), width, depth);
        let rules = meadow(4.0);
        let surfaces = vec![ScatterSurface { key: 1, mesh: &quad, material: "grass" }];
        let field = ScatterField::new(surfaces, rules.iter(), seed, 1.0);

        let placed = count(&field.place_all()) as f32;

        let expected = 4.0 * width * depth;
        prop_assert!(
            (placed - expected).abs() <= 4.0 * expected.sqrt() + 1.0,
            "placed {placed}, expected {expected}"
        );
    }
}

fn world_of(meshes: &[(&WorldMesh, u32)]) -> PhysicsWorld {
    let mut world = PhysicsWorld::new();
    for (id, (mesh, tag)) in meshes.iter().enumerate() {
        world.set_world_mesh(WorldMeshId(id as u64), mesh, HitTag(*tag));
    }
    world.step(1.0 / 60.0);
    world
}

fn down_from(world: &PhysicsWorld, origin: Vec3) -> Option<moho_physics::RayHit> {
    world.cast_ray(&RayQuery {
        origin,
        direction: Vec3::NEG_Y,
        max_distance: 10.0,
        ignore: None,
    })
}

#[test]
fn a_ray_through_a_piece_hits_the_surface_below() {
    let fixture = Fixture::new();
    let world = world_of(&[(&fixture.grass, 1), (&fixture.stone, 2)]);
    let bare = down_from(&world, Vec3::new(0.0, 2.0, 0.0)).expect("grass is hit with no rule");
    assert_eq!(bare.tag, HitTag(1));
    assert!((bare.point.y - GRASS_Y).abs() < 1e-3);
    let rules = meadow(4.0);
    let placed = instances(&field(&fixture, &rules, 7).place_all());
    assert!(!placed.is_empty());

    for piece in placed.iter().step_by(20) {
        let hit = down_from(&world, piece.position + Vec3::new(0.0, 2.0, 0.0))
            .expect("ray reaches the surface");

        assert_eq!(hit.tag, HitTag(1), "piece at {}", piece.position);
        assert!((hit.point.y - piece.position.y).abs() < 1e-3);
        assert!((hit.distance - 2.0).abs() < 1e-3);
    }
}

#[test]
fn placement_leaves_the_level_unchanged() {
    let fixture = Fixture::new();
    let level = Level {
        meshes: vec![
            LevelMesh {
                mesh: fixture.grass.clone(),
                material: Some("grass".to_owned()),
            },
            LevelMesh {
                mesh: fixture.stone.clone(),
                material: Some("stone".to_owned()),
            },
        ],
        markers: vec![LevelMarker {
            name: "spawn".to_owned(),
            position: Vec3::new(1.0, 0.0, 2.0),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            properties: BTreeMap::new(),
        }],
    };
    let positions_before: Vec<Vec<[f32; 3]>> = level
        .meshes
        .iter()
        .map(|m| m.mesh.positions().to_vec())
        .collect();
    let indices_before: Vec<Vec<u32>> = level
        .meshes
        .iter()
        .map(|m| m.mesh.indices().to_vec())
        .collect();
    let markers_before = level.markers.clone();
    let rules = meadow(4.0);
    let surfaces = level
        .meshes
        .iter()
        .enumerate()
        .map(|(key, m)| ScatterSurface {
            key: key as u32,
            mesh: &m.mesh,
            material: m.material.as_deref().unwrap_or_default(),
        });

    let placed = ScatterField::new(surfaces, rules.iter(), 7, 1.0).place_all();

    assert!(count(&placed) > 0, "scatter was placed");
    let positions_after: Vec<Vec<[f32; 3]>> = level
        .meshes
        .iter()
        .map(|m| m.mesh.positions().to_vec())
        .collect();
    let indices_after: Vec<Vec<u32>> = level
        .meshes
        .iter()
        .map(|m| m.mesh.indices().to_vec())
        .collect();
    assert_eq!(positions_before, positions_after);
    assert_eq!(indices_before, indices_after);
    assert_eq!(markers_before, level.markers);
    assert_eq!(level.meshes.len(), 2);
}

const MEADOW: &str = "[meadow]\nmaterial = \"grass\"\ndensity = 4.0\n\
                          pieces = [{ model = \"scatter/grass_clump.glb\" }]\n";

fn reason_of(error: &ContentError) -> (&str, &str) {
    match error {
        ContentError::Invalid { id, reason, .. } => (id, reason),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn a_rule_reads_from_toml() {
    let defs = rules(&format!(
        "{MEADOW}\n[boulders]\nmaterial = \"stone\"\ndensity = 0.5\n\
             pieces = [{{ model = \"scatter/boulder.glb\" }}]\ninteraction = \"loose\"\n"
    ));

    let meadow = defs.get("meadow").expect("meadow");
    let boulders = defs.get("boulders").expect("boulders");

    assert_eq!(meadow.material(), "grass");
    assert!((meadow.density() - 4.0).abs() < f32::EPSILON);
    assert_eq!(
        meadow.pieces(),
        [ScatterPiece {
            model: "scatter/grass_clump.glb".to_owned()
        }]
    );
    assert_eq!(meadow.interaction(), Interaction::None);
    assert_eq!(boulders.material(), "stone");
    assert!((boulders.density() - 0.5).abs() < f32::EPSILON);
    assert_eq!(boulders.interaction(), Interaction::Loose);
}

#[test]
fn a_rule_reads_every_interaction_name() {
    for (name, kind) in [
        ("none", Interaction::None),
        ("solid", Interaction::Solid),
        ("soft", Interaction::Soft),
        ("loose", Interaction::Loose),
    ] {
        let defs = rules(&rule_text("thing", "grass", 1.0, Some(name)));

        assert_eq!(defs.get("thing").expect("thing").interaction(), kind);
    }
}

#[test]
fn a_rule_refuses_an_unknown_interaction() {
    let error = load_error(&rule_text("thing", "grass", 1.0, Some("sticky")));

    let (id, _) = reason_of(&error);
    assert_eq!(id, "thing");
}

#[test]
fn a_rule_refuses_unknown_fields() {
    let on_rule = load_error(&format!("{MEADOW}colour = \"green\"\n"));
    let on_piece = load_error(
        "[meadow]\nmaterial = \"grass\"\ndensity = 4.0\n\
             pieces = [{ model = \"a.glb\", weight = 2 }]\n",
    );

    let (rule_id, rule_reason) = reason_of(&on_rule);
    let (piece_id, piece_reason) = reason_of(&on_piece);
    assert_eq!(rule_id, "meadow");
    assert!(rule_reason.contains("colour"), "{rule_reason}");
    assert_eq!(piece_id, "meadow");
    assert!(piece_reason.contains("weight"), "{piece_reason}");
}

#[test]
fn a_rule_refuses_density_out_of_range() {
    for density in ["0.0", "-1.0", "nan", "inf", "100.5", "1e30"] {
        let error = load_error(&format!(
            "[meadow]\nmaterial = \"grass\"\ndensity = {density}\n\
                 pieces = [{{ model = \"a.glb\" }}]\n"
        ));

        let (id, reason) = reason_of(&error);
        assert_eq!(id, "meadow", "density {density}");
        assert!(reason.contains("density"), "density {density}: {reason}");
    }
}

#[test]
fn a_rule_accepts_density_up_to_the_maximum() {
    for density in [0.001, 1.0, MAX_DENSITY] {
        let defs = rules(&rule_text("meadow", "grass", density, None));

        let read = defs.get("meadow").expect("meadow").density();

        assert!((read - density).abs() < f32::EPSILON, "density {density}");
    }
}

#[test]
fn a_rule_refuses_zero_or_several_pieces() {
    let none = load_error("[meadow]\nmaterial = \"grass\"\ndensity = 4.0\npieces = []\n");
    let several = load_error(
        "[meadow]\nmaterial = \"grass\"\ndensity = 4.0\n\
             pieces = [{ model = \"a.glb\" }, { model = \"b.glb\" }]\n",
    );

    for error in [&none, &several] {
        let (id, reason) = reason_of(error);
        assert_eq!(id, "meadow");
        assert!(reason.contains("piece"), "{reason}");
    }
}

#[test]
fn a_rule_refuses_a_missing_required_field() {
    for text in [
        "[meadow]\ndensity = 4.0\npieces = [{ model = \"a.glb\" }]\n",
        "[meadow]\nmaterial = \"grass\"\npieces = [{ model = \"a.glb\" }]\n",
        "[meadow]\nmaterial = \"grass\"\ndensity = 4.0\n",
    ] {
        let error = load_error(text);

        assert_eq!(reason_of(&error).0, "meadow");
    }
}

#[test]
fn rules_load_through_content_definitions() {
    let base = write_root(&format!(
        "{MEADOW}\n{}",
        rule_text("boulders", "stone", 1.0, Some("solid"))
    ));
    let mods = tempfile::tempdir().expect("mods dir");
    let modded = mods.path().join("denser");
    std::fs::create_dir(&modded).expect("mod dir");
    std::fs::write(
        modded.join("scatter.toml"),
        rule_text("meadow", "grass", 8.0, None),
    )
    .expect("write mod scatter.toml");
    let roots = ContentRoots::base(base.path())
        .expect("base")
        .with_mods(mods.path(), &["denser".to_owned()])
        .expect("mod root");

    let defs = load_kind::<ScatterRule>(&roots, "scatter").expect("rules load");

    assert_eq!(
        defs.iter().map(|(id, _)| id).collect::<Vec<_>>(),
        ["boulders", "meadow"]
    );
    assert!((defs.require("meadow").expect("meadow").density() - 8.0).abs() < f32::EPSILON);
    assert!(matches!(
        defs.require("absent"),
        Err(ContentError::MissingId { .. })
    ));
}

#[test]
fn a_bad_density_names_the_file_and_the_rule_id() {
    let dir = write_root(&format!(
        "{}{}",
        rule_text("alpha", "grass", 4.0, None),
        rule_text("beta_bad", "grass", 0.0, None)
    ));

    let error = load_rules_from(dir.path()).expect_err("beta_bad is refused");

    match error {
        ContentError::Invalid { file, id, .. } => {
            assert_eq!(id, "beta_bad");
            assert!(file.ends_with("scatter.toml"), "{}", file.display());
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[test]
fn a_huge_density_scale_is_capped_at_the_maximum_scale() {
    let fixture = Fixture::new();
    let rules = meadow(4.0);
    let capped = field_with_scale(&fixture, &rules, 7, MAX_DENSITY_SCALE).place_all();

    for scale in [f32::MAX, 1e9] {
        let started = std::time::Instant::now();
        let placed = field_with_scale(&fixture, &rules, 7, scale).place_all();

        assert_eq!(placed, capped, "scale {scale}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "scale {scale} was slow"
        );
    }
    assert!(count(&capped) > 0);
}

#[test]
fn a_triangle_wholly_beyond_the_coordinate_limit_is_skipped_without_indexing_cells() {
    let giant = mesh_of(
        vec![
            [10000.0, 0.0, 10000.0],
            [70000.0, 0.0, 10000.0],
            [10000.0, 0.0, 70000.0],
        ],
        vec![0, 2, 1],
    );
    let rules = meadow(4.0);
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &giant,
        material: "grass",
    }];

    let field = ScatterField::new(surfaces, rules.iter(), 7, 1.0);

    assert_eq!(field.cells().count(), 0);
    assert_eq!(field.skipped_triangles(), 1);
    assert!(field.place_all().is_empty());
}

#[test]
fn a_twenty_kilometre_quad_places_only_inside_the_coordinate_limit() {
    let backdrop = flat_quad(Vec3::new(-10000.0, GRASS_Y, -10000.0), 20000.0, 20000.0);
    let rules = meadow(1.0);
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &backdrop,
        material: "grass",
    }];

    let field = ScatterField::new(surfaces, rules.iter(), 7, 1.0);

    assert_eq!(
        field.cells().count(),
        1024 * 1024,
        "every cell of the range"
    );
    assert!(field.cells().all(|cell| (-512..512).contains(&cell.x)));
    assert!(field.cells().all(|cell| (-512..512).contains(&cell.z)));
    assert_eq!(field.skipped_triangles(), 2, "both triangles are cut");
    // The corner cells of the range: placing all of its 268 million pieces is a tool's job.
    for (x, z) in [(-512, -512), (-512, 511), (511, -512), (511, 511)] {
        let cell = CellCoord { x, z };
        let placed = instances(&field.place_cell(cell));
        assert!(!placed.is_empty(), "{cell:?} placed nothing");
        for piece in &placed {
            let p = piece.position;
            assert_eq!(cell_of(p), cell, "{piece:?}");
            assert!(p.x.abs() <= 8192.0 && p.z.abs() <= 8192.0, "{piece:?}");
        }
    }
}

#[test]
fn a_triangle_with_a_non_finite_vertex_is_counted_and_places_nothing() {
    let broken = mesh_of(
        vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [f32::NAN, 0.0, 10.0]],
        vec![0, 2, 1],
    );
    let rules = meadow(4.0);
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &broken,
        material: "grass",
    }];

    let field = ScatterField::new(surfaces, rules.iter(), 7, 1.0);

    assert_eq!(field.skipped_triangles(), 1);
    assert_eq!(field.cells().count(), 0);
}

#[test]
fn a_triangle_at_eight_thousand_metres_still_places() {
    let far = mesh_of(
        vec![
            [7980.0, 0.0, 7980.0],
            [8000.0, 0.0, 7980.0],
            [7980.0, 0.0, 8000.0],
        ],
        vec![0, 2, 1],
    );
    let rules = meadow(4.0);
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &far,
        material: "grass",
    }];

    let field = ScatterField::new(surfaces, rules.iter(), 7, 1.0);

    assert_eq!(field.skipped_triangles(), 0);
    assert!(field.cells().count() > 0);
    let placed = instances(&field.place_all());
    assert!(!placed.is_empty());
    assert!(
        placed
            .iter()
            .all(|piece| piece.position.x >= 7980.0 && piece.position.z >= 7980.0)
    );
}

/// One triangle inside cell (0, 0) with area 7 m².
fn small_triangle() -> WorldMesh {
    mesh_of(
        vec![[1.0, 0.0, 1.0], [8.0, 0.0, 1.0], [1.0, 0.0, 3.0]],
        vec![0, 2, 1],
    )
}

#[test]
fn an_expected_count_above_one_rounds_to_floor_or_floor_plus_one() {
    let triangle = small_triangle();
    let rules = meadow(0.5);
    let seeds = 400_u64;

    let counts: Vec<usize> = (0..seeds)
        .map(|seed| {
            let surfaces = vec![ScatterSurface {
                key: 1,
                mesh: &triangle,
                material: "grass",
            }];
            count(&ScatterField::new(surfaces, rules.iter(), seed, 1.0).place_all())
        })
        .collect();

    assert_eq!(counts.iter().min(), Some(&3));
    assert_eq!(counts.iter().max(), Some(&4));
    let mean = counts.iter().sum::<usize>() as f32 / seeds as f32;
    assert!((mean - 3.5).abs() < 0.15, "mean count {mean}, expected 3.5");
}

#[test]
fn a_fixed_field_places_these_exact_pieces() {
    let triangle = small_triangle();
    let rules = meadow(0.5);
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &triangle,
        material: "grass",
    }];

    let placed = instances(&ScatterField::new(surfaces, rules.iter(), 42, 1.0).place_all());

    let got: Vec<[f32; 4]> = placed
        .iter()
        .map(|p| [p.position.x, p.position.z, p.yaw, p.rank])
        .collect();
    let golden = [
        [1.507_865_2, 2.107_476_5, 5.318_331_2, 0.792_164_6],
        [1.880_942_6, 1.786_247, 6.078_898, 0.461_671_95],
        [2.116_641, 1.939_999_6, 0.815_878_9, 0.337_791_68],
        [3.301_498_7, 1.565_679_6, 2.053_850_2, 0.049_699_068],
    ];
    assert_eq!(got.len(), golden.len());
    for (piece, expected) in got.iter().zip(golden) {
        for (value, want) in piece.iter().zip(expected) {
            assert!(
                (value - want).abs() < 1e-4,
                "{got:?} differs from {golden:?}"
            );
        }
    }
}

#[test]
fn points_in_a_multi_fan_polygon_follow_the_fan_areas() {
    let wedge = mesh_of(
        vec![[0.0, 0.0, 0.0], [32.0, 0.0, 0.0], [0.0, 0.0, 8.0]],
        vec![0, 2, 1],
    );
    let rules = meadow(20.0);
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &wedge,
        material: "grass",
    }];
    let field = ScatterField::new(surfaces, rules.iter(), 1, 1.0);

    let placed = instances(&field.place_cell(CellCoord { x: 0, z: 0 }));

    let expected = 96.0 * 20.0;
    assert!(
        (placed.len() as f32 - expected).abs() <= expected * 0.05,
        "placed {}, expected {expected}",
        placed.len()
    );
    for piece in &placed {
        let p = piece.position;
        assert!(
            (0.0..=16.0).contains(&p.x) && p.z >= 0.0 && p.z <= 8.0 - p.x / 4.0 + 1e-3,
            "piece at {p} lies outside the clipped polygon"
        );
    }
    let west = placed.iter().filter(|p| p.position.x < 8.0).count();
    let share = west as f32 / placed.len() as f32;
    assert!(
        (share - 56.0 / 96.0).abs() < 0.04,
        "west half holds {share} of the pieces, expected {}",
        56.0 / 96.0
    );
    let low = placed
        .iter()
        .filter(|p| p.position.z < p.position.x / 4.0)
        .count();
    let low_share = low as f32 / placed.len() as f32;
    assert!(
        (low_share - 32.0 / 96.0).abs() < 0.04,
        "lower fan holds {low_share} of the pieces, expected {}",
        32.0 / 96.0
    );
}

#[test]
fn fan_points_stay_inside_the_triangle_they_fan_from() {
    let polygon = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(4.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 4.0),
    ];
    let fans = Fans::of(&polygon);

    for key in 0..2_000 {
        let p = fans.point(&polygon, &mut Stream::new(key));

        assert!(
            p.x >= 0.0 && p.z >= 0.0 && p.x + p.z <= 4.0 + 1e-4,
            "point {p} lies outside the triangle (key {key})"
        );
    }
}

#[test]
fn fan_point_follows_the_documented_draw_order() {
    let polygon = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(4.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 4.0),
    ];
    let fans = Fans::of(&polygon);
    let mut draws = Stream::new(11);
    let _choice = draws.next_f32();
    let root = draws.next_f32().sqrt();
    let along = draws.next_f32();

    let p = fans.point(&polygon, &mut Stream::new(11));

    let expected = polygon[1] * (root * (1.0 - along)) + polygon[2] * (root * along);
    assert!(
        (p - expected).length() < 1e-4,
        "got {p}, expected {expected}"
    );
}

#[test]
fn fan_choice_at_an_exact_area_boundary_takes_the_next_triangle() {
    let polygon = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(0.0, 0.0, 1.0),
    ];
    let draw = f64::from(Stream::new(5).next_f32());
    let fans = Fans {
        areas: vec![draw, 1.0 - draw],
        total: 1.0,
    };

    let p = fans.point(&polygon, &mut Stream::new(5));

    assert!(p.z > p.x, "point {p} came from the first fan triangle");
}

#[test]
fn fan_choice_past_the_summed_areas_takes_the_last_triangle() {
    let polygon = [
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 1.0),
        Vec3::new(0.0, 0.0, 1.0),
    ];
    let fans = Fans {
        areas: vec![1.0, 1.0],
        total: 3.0,
    };
    let key = (0..10_000_u64)
        .find(|&key| Stream::new(key).next_f32() > 0.9)
        .expect("some key draws above 0.9");

    let p = fans.point(&polygon, &mut Stream::new(key));

    assert!(
        p.z > p.x,
        "point {p} did not come from the last fan triangle"
    );
}

#[test]
fn rounding_up_needs_the_draw_strictly_below_the_fraction() {
    let seed = 3;
    let polygon = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    ];
    let cell = CellCoord { x: 0, z: 0 };
    let id_hash = fnv1a("meadow");
    let key = [id_hash, 1, 0, 0, 0]
        .into_iter()
        .fold(mix64(seed), fold_key);
    let draw = Stream::new(key).next_f32();
    let field = ScatterField {
        seed,
        scale: 1.0,
        rules: vec![ActiveRule {
            id: "meadow".to_owned(),
            id_hash,
            material: "grass".to_owned(),
            density: draw * 2.0,
        }],
        skipped: Vec::new(),
        cells: BTreeMap::new(),
        skipped_triangles: 0,
    };
    let patch = Patch {
        rule: 0,
        surface: 1,
        triangle: 0,
        polygon,
        max_area: patch_area_cap(1.0),
    };
    let mut placed = Vec::new();

    field.place_patch(cell, &patch, &mut placed);

    assert!(
        placed.is_empty(),
        "an expected count equal to the draw must round down"
    );
}

#[test]
fn rounding_up_places_one_piece_when_the_fraction_exceeds_the_draw() {
    let seed = 3;
    let polygon = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    ];
    let cell = CellCoord { x: 0, z: 0 };
    let id_hash = fnv1a("meadow");
    let key = [id_hash, 1, 0, 0, 0]
        .into_iter()
        .fold(mix64(seed), fold_key);
    let draw = Stream::new(key).next_f32();
    let field = ScatterField {
        seed,
        scale: 1.0,
        rules: vec![ActiveRule {
            id: "meadow".to_owned(),
            id_hash,
            material: "grass".to_owned(),
            density: (draw * 2.0).next_up(),
        }],
        skipped: Vec::new(),
        cells: BTreeMap::new(),
        skipped_triangles: 0,
    };
    let patch = Patch {
        rule: 0,
        surface: 1,
        triangle: 0,
        polygon,
        max_area: patch_area_cap(1.0),
    };
    let mut placed = Vec::new();

    field.place_patch(cell, &patch, &mut placed);

    assert_eq!(
        placed.len(),
        1,
        "an expected count just above the draw must round up"
    );
}

#[test]
fn a_polygon_larger_than_its_cell_places_only_a_whole_cells_pieces() {
    // No clip of a real triangle gives this 100 m square; the cap is what keeps a degenerate
    // one from asking for its full area's pieces.
    let polygon = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(100.0, 0.0, 0.0),
        Vec3::new(100.0, 0.0, 100.0),
        Vec3::new(0.0, 0.0, 100.0),
    ];
    let field = ScatterField {
        seed: 3,
        scale: 1.0,
        rules: vec![ActiveRule {
            id: "meadow".to_owned(),
            id_hash: fnv1a("meadow"),
            material: "grass".to_owned(),
            density: MAX_DENSITY,
        }],
        skipped: Vec::new(),
        cells: BTreeMap::new(),
        skipped_triangles: 0,
    };
    let patch = Patch {
        rule: 0,
        surface: 1,
        triangle: 0,
        polygon,
        max_area: patch_area_cap(1.0),
    };
    let mut placed = Vec::new();

    field.place_patch(CellCoord { x: 0, z: 0 }, &patch, &mut placed);

    // A flat cell's 256 m² with 1% to spare, at 100 per m².
    let expected = 256.0 * 1.01 * 100.0;
    assert!(
        (placed.len() as f64 - expected).abs() <= 1.0,
        "placed {}, expected {expected}",
        placed.len()
    );
}

#[test]
fn two_none_rules_on_one_material_each_place_pieces() {
    let fixture = Fixture::new();
    let both = rules(&format!(
        "{}{}",
        rule_text("meadow", "grass", 4.0, None),
        rule_text("tufts", "grass", 3.0, None)
    ));

    let sets = field(&fixture, &both, 7).place_all();

    for id in ["meadow", "tufts"] {
        let set = sets
            .iter()
            .find(|set| set.rule == id)
            .unwrap_or_else(|| panic!("{id} has a piece set"));
        assert!(!set.instances.is_empty(), "{id} places pieces");
    }
}

fn flat_triangle_at(x: f32, z: f32) -> [Vec3; 3] {
    [
        Vec3::new(x, 0.0, z),
        Vec3::new(x + 10.0, 0.0, z),
        Vec3::new(x, 0.0, z + 10.0),
    ]
}

#[test]
fn a_triangle_beyond_the_coordinate_limit_on_any_one_side_is_not_placeable() {
    let beyond = [
        ("east", flat_triangle_at(9000.0, 0.0)),
        ("west", flat_triangle_at(-9010.0, 0.0)),
        ("north", flat_triangle_at(0.0, 9000.0)),
        ("south", flat_triangle_at(0.0, -9010.0)),
    ];

    for (side, corners) in beyond {
        assert_eq!(
            placeable_upness(&corners),
            None,
            "{side} of the limit was placeable"
        );
    }
}

#[test]
fn a_triangle_past_the_coordinate_limit_on_any_one_side_counts_as_cut() {
    let crossing = [
        ("east", flat_triangle_at(MAX_COORDINATE - 5.0, 0.0)),
        ("west", flat_triangle_at(-MAX_COORDINATE - 5.0, 0.0)),
        ("north", flat_triangle_at(0.0, MAX_COORDINATE - 5.0)),
        ("south", flat_triangle_at(0.0, -MAX_COORDINATE - 5.0)),
    ];

    for (side, corners) in crossing {
        assert!(reaches_past_range(&corners), "{side} crossing was not cut");
    }
}

#[test]
fn a_triangle_ending_on_the_coordinate_limit_is_not_cut() {
    let ending = [
        ("east", flat_triangle_at(MAX_COORDINATE - 10.0, 0.0)),
        ("west", flat_triangle_at(-MAX_COORDINATE, 0.0)),
        ("north", flat_triangle_at(0.0, MAX_COORDINATE - 10.0)),
        ("south", flat_triangle_at(0.0, -MAX_COORDINATE)),
    ];

    for (side, corners) in ending {
        assert!(!reaches_past_range(&corners), "{side} edge contact was cut");
    }
}

#[test]
fn a_triangle_touching_the_coordinate_limit_is_placeable() {
    let touching = [
        ("east", flat_triangle_at(MAX_COORDINATE, 0.0)),
        ("west", flat_triangle_at(-MAX_COORDINATE - 10.0, 0.0)),
        ("north", flat_triangle_at(0.0, MAX_COORDINATE)),
        ("south", flat_triangle_at(0.0, -MAX_COORDINATE - 10.0)),
    ];

    for (side, corners) in touching {
        assert_eq!(
            placeable_upness(&corners),
            Some(1.0),
            "{side} limit contact was refused"
        );
    }
}

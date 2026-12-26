use super::*;
use glam::Vec3;
use moho_core::content::{ContentError, ContentRoots, Definitions, load_kind};
use moho_render_api::WorldMesh;
use proptest::prelude::*;

const GRASS_Y: f32 = 0.0;
const GRAVEL_Y: f32 = 0.5;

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

/// A 20 m x 20 m quad over x and z in `0..20`, rotated about the X axis by `degrees`.
fn sloped_quad(degrees: f32) -> WorldMesh {
    sloped_quad_with(degrees, FRONT)
}

const FRONT: [u32; 6] = [0, 2, 1, 0, 3, 2];
const REVERSED: [u32; 6] = [0, 1, 2, 0, 2, 3];

fn sloped_quad_with(degrees: f32, indices: [u32; 6]) -> WorldMesh {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let corners = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]
        .map(|[x, z]: [f32; 2]| [x, -z * sin, z * cos])
        .to_vec();
    mesh_of(corners, indices.to_vec())
}

/// A 20 m x 20 m grass quad beside a 20 m x 20 m gravel quad; both straddle cell borders.
struct Fixture {
    grass: WorldMesh,
    gravel: WorldMesh,
}

impl Fixture {
    fn new() -> Self {
        Self {
            grass: flat_quad(Vec3::new(-8.0, GRASS_Y, -8.0), 20.0, 20.0),
            gravel: flat_quad(Vec3::new(12.0, GRAVEL_Y, -8.0), 20.0, 20.0),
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
                mesh: &self.gravel,
                material: "gravel",
            },
        ]
    }
}

/// One rule's TOML section; `extra` holds optional rule fields, `pieces` the inline tables.
fn rule_toml(id: &str, material: &str, density: f32, extra: &str, pieces: &str) -> String {
    format!(
        "[{id}]\nmaterial = \"{material}\"\ndensity = {density:?}\n{extra}\n\
         pieces = [{pieces}]\n"
    )
}

fn load(text: &str) -> Result<Definitions<ScatterRule>, ContentError> {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("scatter.toml"), text).expect("write scatter.toml");
    let roots = ContentRoots::base(dir.path()).expect("root exists");
    load_kind::<ScatterRule>(&roots, "scatter")
}

fn rules(text: &str) -> Definitions<ScatterRule> {
    load(text).expect("rules load")
}

fn reason_of(text: &str) -> String {
    match load(text).expect_err("rule is refused") {
        ContentError::Invalid { id, reason, .. } => {
            assert_eq!(id, "meadow");
            reason
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
}

fn place(fixture: &Fixture, rules: &Definitions<ScatterRule>, seed: u64) -> Vec<PieceSet> {
    ScatterField::new(fixture.surfaces(), rules.iter(), seed, 1.0).place_all()
}

fn instances_of(sets: &[PieceSet]) -> impl Iterator<Item = &ScatterInstance> {
    sets.iter().flat_map(|set| set.instances.iter())
}

fn count(sets: &[PieceSet]) -> usize {
    sets.iter().map(|set| set.instances.len()).sum()
}

fn sets_of_rule<'a>(sets: &'a [PieceSet], rule: &str) -> Vec<&'a PieceSet> {
    sets.iter().filter(|set| set.rule == rule).collect()
}

const GRASS_PIECES: &str = "{ model = \"scatter/a.glb\" }";

#[test]
fn pieces_mix_by_weight() {
    let fixture = Fixture::new();
    let rules = rules(&rule_toml(
        "meadow",
        "grass",
        4.0,
        "",
        "{ model = \"scatter/a.glb\", weight = 3.0 }, { model = \"scatter/b.glb\", weight = 1.0 }",
    ));

    let sets = place(&fixture, &rules, 7);

    let of_piece = |piece: usize| {
        sets.iter()
            .filter(|set| set.rule == "meadow" && set.piece == piece)
            .map(|set| set.instances.len())
            .sum::<usize>()
    };
    let (a, b) = (of_piece(0), of_piece(1));
    assert!(b > 0, "piece B should be placed");
    assert_eq!(a + b, count(&sets), "only pieces 0 and 1 exist");
    let share = a as f32 / (a + b) as f32;
    assert!(
        (0.70..=0.80).contains(&share),
        "A share {share} outside [0.70, 0.80]"
    );
    let single = place(&fixture, &rules_of_one_piece("meadow", "grass", 4.0), 7);
    assert_eq!(
        count(&sets),
        count(&single),
        "the piece draw must not change the count"
    );
    assert_eq!(
        position_bits(&sets),
        position_bits(&single),
        "the piece draw must not move any piece"
    );
}

fn rules_of_one_piece(id: &str, material: &str, density: f32) -> Definitions<ScatterRule> {
    rules(&rule_toml(id, material, density, "", GRASS_PIECES))
}

fn position_bits(sets: &[PieceSet]) -> Vec<[u32; 3]> {
    let mut all: Vec<[u32; 3]> = sets
        .iter()
        .flat_map(|set| set.instances.iter())
        .map(|i| i.position.to_array().map(f32::to_bits))
        .collect();
    all.sort_unstable();
    all
}

#[test]
fn every_scale_lies_in_the_size_range() {
    let fixture = Fixture::new();
    let rules = rules(&rule_toml(
        "meadow",
        "grass",
        4.0,
        "size = [0.8, 1.2]",
        GRASS_PIECES,
    ));

    let sets = place(&fixture, &rules, 7);

    let scales: Vec<f32> = sets
        .iter()
        .flat_map(|set| set.instances.iter().map(|i| i.scale))
        .collect();
    assert!(scales.len() > 100, "the fixture should place many pieces");
    assert!(
        scales.iter().all(|s| (0.8..=1.2).contains(s)),
        "a scale left [0.8, 1.2]"
    );
    let low = scales.iter().copied().fold(f32::INFINITY, f32::min);
    let high = scales.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(low < 0.85, "scales never come near the minimum: {low}");
    assert!(high > 1.15, "scales never come near the maximum: {high}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(20_000))]

    #[test]
    fn proptest_scale_between_never_leaves_its_bounds(
        min in 0.001f32..=100.0,
        span in 0.0f32..=1.0,
    ) {
        let max = (min + span * (100.0 - min)).clamp(min, 100.0);
        let step = 1.0 / 16_777_216.0;

        for u in [0.0, step, 0.5, 1.0 - step] {
            let scale = scale_between([min, max], u);

            prop_assert!(
                min <= scale && scale <= max,
                "u {u} gave {scale} outside [{min}, {max}]"
            );
        }
    }
}

#[test]
fn scale_between_keeps_the_largest_draw_inside_named_ranges() {
    let top = 1.0 - 1.0 / 16_777_216.0;

    for range in [
        [0.1, 100.0],
        [0.8, 1.2],
        [0.001, 100.0],
        [1.0, 100.0],
        [0.3, 0.7],
    ] {
        let scale = scale_between(range, top);

        assert!(
            range[0] <= scale && scale <= range[1],
            "{range:?} gave {scale}"
        );
    }
}

#[test]
fn three_equal_weights_split_pieces_in_thirds() {
    let fixture = Fixture::new();
    let rules = rules(&rule_toml(
        "meadow",
        "grass",
        4.0,
        "",
        "{ model = \"scatter/a.glb\" }, { model = \"scatter/b.glb\" }, \
         { model = \"scatter/c.glb\" }",
    ));

    let sets = place(&fixture, &rules, 7);

    let total = count(&sets) as f32;
    let indices: Vec<usize> = sets.iter().map(|set| set.piece).collect();
    assert_eq!(indices, [0, 1, 2], "one set per piece, in index order");
    for set in &sets {
        let share = set.instances.len() as f32 / total;
        assert!(
            (share - 1.0 / 3.0).abs() <= 0.05,
            "piece {} holds {share}",
            set.piece
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn proptest_scale_stays_in_any_valid_range(
        min in 0.01f32..=100.0,
        span in 0.0f32..=1.0,
        seed in any::<u64>(),
    ) {
        let max = (min + span * (100.0 - min)).clamp(min, 100.0);
        let fixture = Fixture::new();
        let rules = rules(&rule_toml(
            "meadow",
            "grass",
            0.5,
            &format!("size = [{min:?}, {max:?}]"),
            GRASS_PIECES,
        ));

        let sets = place(&fixture, &rules, seed);

        prop_assert!(count(&sets) > 0);
        // Rounding in `min + u * (max - min)` may land one step past `max`.
        let slack = max * 1e-6;
        for set in &sets {
            for instance in &set.instances {
                prop_assert!(
                    instance.scale >= min - slack && instance.scale <= max + slack,
                    "scale {} outside [{min}, {max}]",
                    instance.scale
                );
            }
        }
    }
}

#[test]
fn slope_limit_keeps_pieces_off_steep_ground() {
    let text = rule_toml("meadow", "grass", 4.0, "max_slope = 30.0", GRASS_PIECES);
    let rules = rules(&text);

    for (angle, indices, expect_pieces) in [
        (10.0, FRONT, true),
        (10.0, REVERSED, true),
        (30.0, FRONT, true),
        (45.0, FRONT, false),
    ] {
        let quad = sloped_quad_with(angle, indices);
        let surfaces = vec![ScatterSurface {
            key: 1,
            mesh: &quad,
            material: "grass",
        }];

        let placed = count(&ScatterField::new(surfaces, rules.iter(), 7, 1.0).place_all());

        if expect_pieces {
            assert!(placed > 100, "{angle} degrees should hold pieces: {placed}");
        } else {
            assert_eq!(placed, 0, "{angle} degrees should hold no pieces");
        }
    }
}

#[test]
fn a_looser_slope_limit_keeps_pieces_on_the_same_steep_ground() {
    let rules = rules(&format!(
        "{}{}",
        rule_toml("tight", "grass", 4.0, "max_slope = 30.0", GRASS_PIECES),
        rule_toml("loose", "grass", 4.0, "max_slope = 60.0", GRASS_PIECES),
    ));
    let quad = sloped_quad(45.0);
    let surfaces = vec![ScatterSurface {
        key: 1,
        mesh: &quad,
        material: "grass",
    }];

    let sets = ScatterField::new(surfaces, rules.iter(), 7, 1.0).place_all();

    let of_rule = |id| {
        sets_of_rule(&sets, id)
            .iter()
            .map(|s| s.instances.len())
            .sum::<usize>()
    };
    assert!(
        of_rule("loose") > 100,
        "60 degree limit: {}",
        of_rule("loose")
    );
    assert_eq!(of_rule("tight"), 0, "30 degree limit on 45 degree ground");
}

#[test]
fn two_rules_scatter_only_their_own_material() {
    let fixture = Fixture::new();
    let rules = rules(&format!(
        "{}{}",
        rule_toml("meadow", "grass", 4.0, "", "{ model = \"scatter/a.glb\" }"),
        rule_toml(
            "shingle",
            "gravel",
            4.0,
            "",
            "{ model = \"scatter/b.glb\" }"
        ),
    ));

    let sets = place(&fixture, &rules, 7);

    let grass = sets_of_rule(&sets, "meadow");
    let gravel = sets_of_rule(&sets, "shingle");
    assert!(!grass.is_empty() && !gravel.is_empty());
    assert_eq!(grass.len() + gravel.len(), sets.len());
    for set in grass {
        for piece in &set.instances {
            assert!(
                (piece.position.y - GRASS_Y).abs() < 1e-4,
                "grass piece off grass"
            );
            assert!(
                (-8.0..=12.0).contains(&piece.position.x),
                "grass piece off grass"
            );
        }
    }
    for set in gravel {
        for piece in &set.instances {
            assert!(
                (piece.position.y - GRAVEL_Y).abs() < 1e-4,
                "gravel piece off gravel"
            );
            assert!(
                (12.0..=32.0).contains(&piece.position.x),
                "gravel piece off gravel"
            );
        }
    }
}

#[test]
fn adding_a_gravel_rule_keeps_every_grass_piece() {
    let fixture = Fixture::new();
    let grass_rule = rule_toml("meadow", "grass", 4.0, "", GRASS_PIECES);
    let alone = place(&fixture, &rules(&grass_rule), 7);
    let both = rules(&format!(
        "{grass_rule}{}",
        rule_toml("bank", "gravel", 4.0, "", "{ model = \"scatter/b.glb\" }")
    ));

    let with_gravel = place(&fixture, &both, 7);

    assert!(count(&alone) > 0);
    assert!(!sets_of_rule(&with_gravel, "bank").is_empty());
    assert_eq!(
        sets_of_rule(&alone, "meadow"),
        sets_of_rule(&with_gravel, "meadow")
    );
}

#[test]
fn a_rule_without_the_new_fields_places_as_before() {
    let fixture = Fixture::new();
    let plain = rules(&rule_toml("meadow", "grass", 4.0, "", GRASS_PIECES));
    let explicit = rules(&rule_toml(
        "meadow",
        "grass",
        4.0,
        "size = [1.0, 1.0]\nmax_slope = 90.0",
        "{ model = \"scatter/a.glb\", weight = 1.0 }",
    ));

    let steep = sloped_quad(80.0);
    let place_with_steep = |rules: &Definitions<ScatterRule>| {
        let mut surfaces = fixture.surfaces();
        surfaces.push(ScatterSurface {
            key: 3,
            mesh: &steep,
            material: "grass",
        });
        ScatterField::new(surfaces, rules.iter(), 7, 1.0).place_all()
    };

    let rule = plain.get("meadow").expect("meadow");
    let from_plain = place_with_steep(&plain);
    let from_explicit = place_with_steep(&explicit);

    assert_eq!(rule.size(), 1.0..=1.0);
    assert!((rule.max_slope_degrees() - 90.0).abs() < f32::EPSILON);
    assert!(count(&from_plain) > 0);
    assert!(
        instances_of(&from_plain).any(|i| i.position.y < -1.0),
        "pieces should land on the 80 degree surface"
    );
    assert_eq!(from_plain, from_explicit);
    assert!(
        from_plain
            .iter()
            .all(|set| set.piece == 0 && set.instances.iter().all(|i| i.scale == 1.0))
    );
}

#[test]
fn two_rules_on_one_material_add_their_densities() {
    let fixture = Fixture::new();
    let rules = rules(&format!(
        "{}{}",
        rule_toml("meadow", "grass", 2.0, "", "{ model = \"scatter/a.glb\" }"),
        rule_toml("weeds", "grass", 2.0, "", "{ model = \"scatter/b.glb\" }"),
    ));

    let sets = place(&fixture, &rules, 7);

    let meadow = sets_of_rule(&sets, "meadow");
    let weeds = sets_of_rule(&sets, "weeds");
    assert!(!meadow.is_empty() && !weeds.is_empty());
    let meadow_sets: Vec<PieceSet> = meadow.into_iter().cloned().collect();
    let weeds_sets: Vec<PieceSet> = weeds.into_iter().cloned().collect();
    assert_ne!(
        position_bits(&meadow_sets),
        position_bits(&weeds_sets),
        "each rule places independently"
    );
    let expected = 2.0 * 20.0 * 20.0;
    for (id, sets) in [("meadow", &meadow_sets), ("weeds", &weeds_sets)] {
        let placed = count(sets) as f32;
        assert!(
            (placed - expected).abs() <= expected * 0.10,
            "{id} placed {placed}, expected {expected} +/- 10%"
        );
    }
}

#[test]
fn refuses_zero_or_negative_or_nan_weight() {
    for weight in ["0.0", "-1.0", "nan", "inf"] {
        let text = rule_toml(
            "meadow",
            "grass",
            4.0,
            "",
            &format!("{{ model = \"scatter/a.glb\", weight = {weight} }}"),
        );

        let reason = reason_of(&text);

        assert!(reason.contains("weight"), "weight {weight}: {reason}");
        assert!(!reason.contains("unknown field"), "{reason}");
    }
}

#[test]
fn refuses_size_min_above_max_or_non_positive() {
    for size in [
        "[1.2, 0.8]",
        "[0.0, 1.0]",
        "[-1.0, 1.0]",
        "[nan, 1.0]",
        "[1.0, nan]",
        "[1.0, 100.5]",
        "[1.0, inf]",
    ] {
        let text = rule_toml(
            "meadow",
            "grass",
            4.0,
            &format!("size = {size}"),
            GRASS_PIECES,
        );

        let reason = reason_of(&text);

        assert!(reason.contains("size"), "size {size}: {reason}");
        assert!(!reason.contains("unknown field"), "{reason}");
    }
}

#[test]
fn refuses_slope_outside_0_to_90() {
    for slope in ["-0.5", "90.5", "180.0", "nan", "inf"] {
        let text = rule_toml(
            "meadow",
            "grass",
            4.0,
            &format!("max_slope = {slope}"),
            GRASS_PIECES,
        );

        let reason = reason_of(&text);

        assert!(reason.contains("slope"), "slope {slope}: {reason}");
        assert!(!reason.contains("unknown field"), "{reason}");
    }
}

#[test]
fn accepts_the_inclusive_bounds_of_size_slope_and_weight() {
    for extra in [
        "size = [0.001, 100.0]",
        "size = [100.0, 100.0]",
        "size = [0.5, 0.5]",
        "max_slope = 0.0",
        "max_slope = 90.0",
    ] {
        let text = rule_toml("meadow", "grass", 4.0, extra, GRASS_PIECES);

        let loaded = load(&text);

        assert!(loaded.is_ok(), "{extra}: {:?}", loaded.err());
    }
    let tiny_weight = rule_toml(
        "meadow",
        "grass",
        4.0,
        "",
        "{ model = \"scatter/a.glb\", weight = 1e-6 }",
    );

    let loaded = load(&tiny_weight);

    assert!(loaded.is_ok(), "weight 1e-6: {:?}", loaded.err());
}

#[test]
fn a_rule_reads_its_size_slope_and_weights_from_toml() {
    let defs = rules(&rule_toml(
        "meadow",
        "grass",
        4.0,
        "size = [0.8, 1.2]\nmax_slope = 30.0",
        "{ model = \"scatter/a.glb\", weight = 3.0 }, { model = \"scatter/b.glb\" }",
    ));

    let rule = defs.get("meadow").expect("meadow");

    assert_eq!(rule.size(), 0.8..=1.2);
    assert!((rule.max_slope_degrees() - 30.0).abs() < f32::EPSILON);
    assert_eq!(rule.pieces().len(), 2);
    assert!((rule.pieces()[0].weight - 3.0).abs() < f32::EPSILON);
    assert!((rule.pieces()[1].weight - 1.0).abs() < f32::EPSILON);
}

#[test]
fn refuses_a_rule_with_no_pieces() {
    let text = rule_toml("meadow", "grass", 4.0, "", "");

    let reason = reason_of(&text);

    assert!(reason.contains("piece"), "{reason}");
}

#[test]
fn refuses_more_pieces_than_a_u16_can_index() {
    let pieces = |n: usize| vec![GRASS_PIECES; n].join(", ");
    let at_limit = rule_toml(
        "meadow",
        "grass",
        4.0,
        "",
        &pieces(usize::from(u16::MAX) + 1),
    );
    let over_limit = rule_toml(
        "meadow",
        "grass",
        4.0,
        "",
        &pieces(usize::from(u16::MAX) + 2),
    );

    let accepted = load(&at_limit);
    let reason = reason_of(&over_limit);

    assert!(accepted.is_ok(), "65 536 pieces: {:?}", accepted.err());
    assert!(reason.contains("piece"), "{reason}");
}

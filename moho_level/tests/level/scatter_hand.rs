use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use glam::{Mat4, Quat, Vec3};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{Node, Scene, Xform, floor_prim, write_glb};
use moho_level::bake::run;
use moho_level::{
    BakedPiece, CellCoord, HandMarkerError, HandMarkers, LevelMarker, ScatterBake, ScatterRule,
    level_hash, load,
};

const SEED: u64 = 17;
const EPS: f32 = 1e-4;

fn stone_scene() -> Scene {
    let mut prim = floor_prim(0.0);
    prim.material = Some(0);
    let mut scene = Scene::with_meshes(vec![vec![prim]]);
    scene.materials = vec![Some("stone".into())];
    scene
}

fn rule_of(interaction: &str, density: f32) -> ScatterRule {
    serde_json::from_value(json!({
        "material": "stone",
        "density": density,
        "pieces": [{ "model": "rock_a.glb" }, { "model": "rock_b.glb" }],
        "size": [0.8, 1.2],
        "interaction": interaction,
    }))
    .expect("fixture rule is valid")
}

fn xform(t: [f32; 3], r: Quat, s: [f32; 3]) -> Xform {
    Xform::Trs {
        t,
        r: r.to_array(),
        s,
    }
}

fn marker(name: &str, xform: Xform, extras: Value) -> Node {
    Node {
        xform,
        name: Some(name.into()),
        extras: Some(extras),
        ..Node::default()
    }
}

fn place_extras(rule: &str, piece: u16) -> Value {
    json!({ "moho_scatter": rule, "moho_piece": piece })
}

fn place_at(name: &str, rule: &str, t: [f32; 3], yaw: f32) -> Node {
    marker(
        name,
        xform(t, Quat::from_rotation_y(yaw), [1.0; 3]),
        place_extras(rule, 0),
    )
}

fn clear_box(name: &str, t: [f32; 3], r: Quat, s: [f32; 3]) -> Node {
    marker(name, xform(t, r, s), json!({ "moho_scatter_clear": true }))
}

fn written(markers: Vec<Node>) -> (TempDir, PathBuf) {
    let mut scene = stone_scene();
    for node in markers {
        scene.roots.push(scene.nodes.len());
        scene.nodes.push(node);
    }
    write_glb(&scene)
}

fn try_bake_of(
    path: &Path,
    rules: &[(&str, &ScatterRule)],
    seed: u64,
) -> Result<ScatterBake, HandMarkerError> {
    let geometry = level_hash(path).expect("hashes");
    let level = load(path).expect("loads");
    ScatterBake::bake(&level, geometry, rules, seed)
}

fn baked(markers: Vec<Node>, rules: &[(&str, &ScatterRule)]) -> ScatterBake {
    let (_dir, path) = written(markers);
    try_bake_of(&path, rules, SEED).expect("bakes")
}

/// The generated pieces alone: the same level with no markers.
fn generated(rules: &[(&str, &ScatterRule)]) -> Vec<BakedPiece> {
    baked(vec![], rules).pieces
}

fn bytes_of(bake: &ScatterBake) -> Vec<u8> {
    postcard::to_allocvec(bake).expect("serialises")
}

fn near(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < EPS, "{actual} != {expected}");
}

fn assert_piece(piece: &BakedPiece, rule: u16, index: u16, position: Vec3, yaw: f32, scale: f32) {
    assert_eq!((piece.rule, piece.piece), (rule, index), "{piece:?}");
    assert!(piece.position.distance(position) < EPS, "{piece:?}");
    near(piece.yaw, yaw);
    near(piece.scale, scale);
    assert!((0.0..TAU).contains(&piece.yaw), "{piece:?}");
}

fn in_box(position: Vec3, centre: Vec3, half: Vec3) -> bool {
    let d = (position - centre).abs();
    d.x <= half.x && d.y <= half.y && d.z <= half.z
}

#[test]
fn a_place_marker_adds_one_piece_after_the_generated_ones() {
    let solid = rule_of("solid", 0.25);
    let rules = [("rock", &solid)];
    let before = generated(&rules);
    assert!(before.len() > 40, "there are generated pieces to follow");
    let (_dir, path) = written(vec![place_at(
        "doorway_rock",
        "rock",
        [10.0, 0.0, 4.0],
        FRAC_PI_2,
    )]);

    let bake = try_bake_of(&path, &rules, SEED).expect("bakes");
    fs::write(path.with_file_name("level.scatter.bake"), bytes_of(&bake)).expect("write bake");
    let level = load(&path).expect("loads");

    assert_eq!(bake.pieces.len(), before.len() + 1);
    assert_eq!(bake.pieces[..before.len()], before[..]);
    let hand = bake.pieces.last().expect("a hand piece");
    assert_piece(hand, 0, 0, Vec3::new(10.0, 0.0, 4.0), FRAC_PI_2, 1.0);
    assert_eq!(hand.cell, CellCoord { x: 0, z: 0 });
    assert_eq!(level.scatter, Some(bake));
}

#[test]
fn a_clear_marker_empties_its_box_and_leaves_the_rest() {
    let solid = rule_of("solid", 0.25);
    let rules = [("rock", &solid)];
    let before = generated(&rules);
    let centre = Vec3::new(-4.0, 0.0, -4.0);
    let half = Vec3::new(3.0, 2.0, 3.0);
    let inside = |piece: &BakedPiece| in_box(piece.position, centre, half);
    assert!(before.iter().any(inside), "the box covers generated pieces");

    let bake = baked(
        vec![clear_box(
            "rubble",
            [-4.0, 0.0, -4.0],
            Quat::IDENTITY,
            [6.0, 4.0, 6.0],
        )],
        &rules,
    );

    let kept: Vec<BakedPiece> = before.iter().copied().filter(|p| !inside(p)).collect();
    assert_eq!(bake.pieces, kept);
}

#[test]
fn a_rotated_clear_box_uses_its_own_axes() {
    let solid = rule_of("solid", 0.25);
    let rules = [("rock", &solid)];
    let before = generated(&rules);
    let turned = |piece: &BakedPiece| in_box(piece.position, Vec3::ZERO, Vec3::new(3.0, 2.0, 8.0));
    let unturned =
        |piece: &BakedPiece| in_box(piece.position, Vec3::ZERO, Vec3::new(8.0, 2.0, 3.0));
    assert!(before.iter().any(turned), "the turned box covers pieces");
    assert!(
        before.iter().any(|p| unturned(p) && !turned(p)),
        "the unturned footprint differs from the turned one"
    );

    let bake = baked(
        vec![clear_box(
            "long_wall",
            [0.0; 3],
            Quat::from_rotation_y(FRAC_PI_2),
            [16.0, 4.0, 6.0],
        )],
        &rules,
    );

    let kept: Vec<BakedPiece> = before.iter().copied().filter(|p| !turned(p)).collect();
    assert_eq!(bake.pieces, kept);
}

#[test]
fn a_clear_box_under_a_stretched_parent_keeps_its_slanted_shape() {
    let solid = rule_of("solid", 0.25);
    let rules = [("rock", &solid)];
    let before = generated(&rules);
    let turn = Quat::from_rotation_y(45_f32.to_radians());
    // Undoes the parent's stretch, then the marker's turn and scale.
    let inside = |piece: &BakedPiece| {
        let in_parent = piece.position / Vec3::new(8.0, 1.0, 1.0);
        in_box(
            turn.inverse() * in_parent,
            Vec3::ZERO,
            Vec3::new(1.0, 2.0, 1.0),
        )
    };
    assert!(before.iter().any(inside), "the box covers generated pieces");
    let mut scene = stone_scene();
    let child = scene.nodes.len();
    scene
        .nodes
        .push(clear_box("slanted", [0.0; 3], turn, [2.0, 4.0, 2.0]));
    scene.roots.push(scene.nodes.len());
    scene.nodes.push(Node {
        xform: xform([0.0; 3], Quat::IDENTITY, [8.0, 1.0, 1.0]),
        children: vec![child],
        ..Node::default()
    });
    let (_dir, path) = write_glb(&scene);

    let bake = try_bake_of(&path, &rules, SEED).expect("bakes");

    let kept: Vec<BakedPiece> = before.iter().copied().filter(|p| !inside(p)).collect();
    assert_eq!(bake.pieces, kept);
}

#[test]
fn a_rebake_keeps_hand_pieces_and_clears() {
    let centre = Vec3::new(-4.0, 0.0, -4.0);
    let half = Vec3::new(3.0, 2.0, 3.0);
    let markers = || {
        vec![
            clear_box("rubble", [-4.0, 0.0, -4.0], Quat::IDENTITY, [6.0, 4.0, 6.0]),
            place_at("boulder", "rock", [-4.0, 0.0, -4.0], 1.0),
        ]
    };
    let sparse = rule_of("solid", 0.25);
    let dense = rule_of("solid", 0.5);

    let first = baked(markers(), &[("rock", &sparse)]);
    let second = baked(markers(), &[("rock", &dense)]);

    assert_ne!(first.pieces, second.pieces, "the density changed the bake");
    for bake in [&first, &second] {
        let (hand, generated) = bake.pieces.split_last().expect("pieces");
        assert_piece(hand, 0, 0, centre, 1.0, 1.0);
        assert!(!generated.is_empty());
        assert!(
            generated.iter().all(|p| !in_box(p.position, centre, half)),
            "the cleared box is still empty"
        );
    }
    assert!(second.pieces.len() > first.pieces.len());
}

#[test]
fn a_clear_box_never_removes_a_hand_piece() {
    let solid = rule_of("solid", 0.25);

    let bake = baked(
        vec![
            clear_box("all", [0.0; 3], Quat::IDENTITY, [30.0, 10.0, 30.0]),
            place_at("survivor", "rock", [2.0, 0.0, 3.0], 0.5),
        ],
        &[("rock", &solid)],
    );

    assert_eq!(bake.pieces.len(), 1, "{:?}", bake.pieces);
    assert_piece(&bake.pieces[0], 0, 0, Vec3::new(2.0, 0.0, 3.0), 0.5, 1.0);
}

#[test]
fn two_clear_boxes_both_empty_and_the_rest_is_unchanged() {
    let solid = rule_of("solid", 0.25);
    let rules = [("rock", &solid)];
    let before = generated(&rules);
    let west = Vec3::new(-5.0, 0.0, 0.0);
    let east = Vec3::new(5.0, 0.0, 5.0);
    let half = Vec3::new(3.0, 2.0, 3.0);
    let inside = |piece: &BakedPiece| {
        in_box(piece.position, west, half) || in_box(piece.position, east, half)
    };
    assert!(before.iter().any(|p| in_box(p.position, west, half)));
    assert!(before.iter().any(|p| in_box(p.position, east, half)));

    let bake = baked(
        vec![
            clear_box("west", [-5.0, 0.0, 0.0], Quat::IDENTITY, [6.0, 4.0, 6.0]),
            clear_box("east", [5.0, 0.0, 5.0], Quat::IDENTITY, [6.0, 4.0, 6.0]),
        ],
        &rules,
    );

    let kept: Vec<BakedPiece> = before.iter().copied().filter(|p| !inside(p)).collect();
    assert_eq!(bake.pieces, kept);
}

fn yaw_of(rotation: Quat) -> f32 {
    let solid = rule_of("solid", 0.25);
    let node = marker(
        "leaning",
        xform([2.0, 0.0, 2.0], rotation, [1.0; 3]),
        place_extras("rock", 0),
    );
    let bake = baked(vec![node], &[("rock", &solid)]);
    bake.pieces.last().expect("a hand piece").yaw
}

#[test]
fn a_marker_tipped_by_pitch_or_roll_alone_keeps_its_turn() {
    for tip in [
        Quat::from_rotation_x(30_f32.to_radians()),
        Quat::from_rotation_z(20_f32.to_radians()),
        Quat::from_rotation_x(FRAC_PI_2),
        Quat::from_rotation_z(FRAC_PI_2),
        Quat::from_rotation_x(135_f32.to_radians()),
    ] {
        near(yaw_of(Quat::from_rotation_y(1.0) * tip), 1.0);
    }
}

#[test]
fn a_combined_tilt_matches_the_shortest_turn_to_upright() {
    let tilted = Quat::from_rotation_y(1.0)
        * Quat::from_rotation_x(30_f32.to_radians())
        * Quat::from_rotation_z(20_f32.to_radians());

    let upright = Quat::from_rotation_arc(tilted * Vec3::Y, Vec3::Y) * tilted;
    let yaw = yaw_of(tilted);

    assert!(
        Quat::from_rotation_y(yaw).dot(upright).abs() > 1.0 - 1e-4,
        "yaw {yaw}"
    );
    assert!(
        (yaw - 1.0).abs() > 0.05,
        "a combined tilt shifts the heading"
    );
}

#[test]
fn a_tiny_turn_and_a_turn_just_short_of_half_keep_their_heading() {
    for turn in [0.001_f32, std::f32::consts::PI - 0.001, -0.001] {
        near(yaw_of(Quat::from_rotation_y(turn)), turn.rem_euclid(TAU));
    }
}

#[test]
fn a_negated_quaternion_is_the_same_heading() {
    for turn in [1.0_f32, -1.0, 3.0] {
        let same = -Quat::from_rotation_y(turn);
        near(yaw_of(same), turn.rem_euclid(TAU));
    }
}

#[test]
fn every_turn_round_the_circle_keeps_its_heading() {
    for step in 0..48 {
        let turn = TAU * (step as f32 + 0.5) / 48.0;
        near(yaw_of(Quat::from_rotation_y(turn)), turn);
    }
}

#[test]
fn a_marker_keeps_its_turn_until_it_is_within_a_tenth_of_a_degree_of_upside_down() {
    let turn = Quat::from_rotation_y(1.0);
    let short_of_flat = |gap: f32| turn * Quat::from_rotation_x(std::f32::consts::PI - gap);

    assert!((yaw_of(short_of_flat(0.005)) - 1.0).abs() < 1e-2);
    near(yaw_of(short_of_flat(0.0005)), 0.0);
}

#[test]
fn a_marker_flipped_upside_down_has_yaw_zero() {
    near(yaw_of(Quat::from_rotation_x(std::f32::consts::PI)), 0.0);
    near(
        yaw_of(Quat::from_rotation_y(1.0) * Quat::from_rotation_z(std::f32::consts::PI)),
        0.0,
    );
}

fn stored_yaw(x: f32, y: f32, z: f32, w: f32) -> f32 {
    let solid = rule_of("solid", 0.25);
    let hand = HandMarkers::from_markers(
        &[level_marker(
            "unnormalised",
            Vec3::new(2.0, 0.0, 2.0),
            Quat::from_xyzw(x, y, z, w),
            Vec3::ONE,
            &[("moho_scatter", "rock")],
        )],
        &[("rock", &solid)],
    )
    .expect("reads");
    hand.pieces()[0].yaw
}

#[test]
fn a_marker_rotation_stored_off_unit_length_gives_the_same_heading() {
    let unit = Quat::from_rotation_y(1.0) * Quat::from_rotation_x(0.7);
    let expected = yaw_of(unit);
    let flipped = Quat::from_rotation_x(std::f32::consts::PI);

    for factor in [2.5_f32, 0.01] {
        near(
            stored_yaw(
                unit.x * factor,
                unit.y * factor,
                unit.z * factor,
                unit.w * factor,
            ),
            expected,
        );
        near(
            stored_yaw(
                flipped.x * factor,
                flipped.y * factor,
                flipped.z * factor,
                flipped.w * factor,
            ),
            0.0,
        );
    }
}

#[test]
fn an_off_unit_rotation_is_judged_upside_down_by_its_unit_form() {
    let turn = Quat::from_rotation_y(1.0);
    let near_flat = turn * Quat::from_rotation_x(std::f32::consts::PI - 0.005);
    let nearly_flat = turn * Quat::from_rotation_x(std::f32::consts::PI - 0.0005);

    let shrunk = stored_yaw(
        near_flat.x * 0.01,
        near_flat.y * 0.01,
        near_flat.z * 0.01,
        near_flat.w * 0.01,
    );
    let grown = stored_yaw(
        nearly_flat.x * 10.0,
        nearly_flat.y * 10.0,
        nearly_flat.z * 10.0,
        nearly_flat.w * 10.0,
    );

    assert!((shrunk - 1.0).abs() < 1e-2, "{shrunk}");
    near(grown, 0.0);
}

#[test]
fn a_negative_heading_is_normalised_into_a_turn() {
    let solid = rule_of("solid", 0.25);

    let bake = baked(
        vec![place_at("left", "rock", [2.0, 0.0, 2.0], -FRAC_PI_2)],
        &[("rock", &solid)],
    );

    let hand = bake.pieces.last().expect("a hand piece");
    assert!(hand.yaw >= 0.0 && hand.yaw < TAU, "{hand:?}");
    near(hand.yaw, 3.0 * FRAC_PI_2);
}

#[test]
fn a_hand_piece_takes_the_largest_axis_scale() {
    let solid = rule_of("solid", 0.25);

    for scale in [[2.5, 1.0, 1.5], [1.0, 2.5, 1.5], [1.0, 1.5, 2.5]] {
        let node = marker(
            "stretched",
            xform([2.0, 0.0, 2.0], Quat::IDENTITY, scale),
            place_extras("rock", 0),
        );

        let bake = baked(vec![node], &[("rock", &solid)]);

        let hand = bake.pieces.last().expect("a hand piece");
        assert!((hand.scale - 2.5).abs() < EPS, "{scale:?} gave {hand:?}");
    }
}

#[test]
fn a_hand_piece_sits_in_the_cell_its_position_falls_in() {
    let solid = rule_of("solid", 0.25);

    let bake = baked(
        vec![place_at("corner", "rock", [-5.0, 0.0, 9.0], 0.0)],
        &[("rock", &solid)],
    );

    let hand = bake.pieces.last().expect("a hand piece");
    assert_eq!(hand.cell, CellCoord { x: -1, z: 0 });
}

#[test]
fn a_piece_index_is_read_from_a_number_or_a_string() {
    let solid = rule_of("solid", 0.25);
    let rules = [("rock", &solid)];
    let by_number = marker(
        "n",
        Xform::translate([1.0, 0.0, 1.0]),
        place_extras("rock", 1),
    );
    let by_text = marker(
        "s",
        Xform::translate([2.0, 0.0, 2.0]),
        json!({ "moho_scatter": "rock", "moho_piece": "1" }),
    );
    let by_default = marker(
        "d",
        Xform::translate([3.0, 0.0, 3.0]),
        json!({ "moho_scatter": "rock" }),
    );
    let before = generated(&rules).len();

    let bake = baked(vec![by_number, by_text, by_default], &rules);

    let indices: Vec<u16> = bake.pieces[before..].iter().map(|p| p.piece).collect();
    assert_eq!(indices, [1, 1, 0]);
}

#[test]
fn hand_pieces_follow_marker_order() {
    let solid = rule_of("solid", 0.25);
    let soft = rule_of("soft", 0.25);
    let cosmetic = rule_of("none", 0.25);
    let rules = [("b", &soft), ("a", &solid), ("c", &cosmetic)];
    let before = generated(&rules);

    let bake = baked(
        vec![
            place_at("one", "b", [10.0, 0.0, 10.0], 0.0),
            place_at("two", "a", [-5.0, 0.0, -5.0], 0.0),
            place_at("three", "b", [-9.0, 0.0, 9.0], 0.0),
        ],
        &rules,
    );

    let ids: Vec<&str> = bake.rules.iter().map(|rule| rule.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"]);
    assert_eq!(bake.pieces[..before.len()], before[..]);
    let hand = &bake.pieces[before.len()..];
    let placed: Vec<(u16, Vec3)> = hand.iter().map(|p| (p.rule, p.position)).collect();
    assert_eq!(
        placed,
        [
            (1, Vec3::new(10.0, 0.0, 10.0)),
            (0, Vec3::new(-5.0, 0.0, -5.0)),
            (1, Vec3::new(-9.0, 0.0, 9.0)),
        ]
    );
}

fn failure_of(markers: Vec<Node>, rules: &[(&str, &ScatterRule)]) -> String {
    let (_dir, path) = written(markers);
    let error = try_bake_of(&path, rules, SEED).expect_err("a bad marker is refused");
    error.to_string()
}

fn assert_names_marker(message: &str, name: &str) {
    assert!(
        message.starts_with(&format!("marker \"{name}\": ")),
        "{message:?}"
    );
}

#[test]
fn an_unknown_rule_is_refused_naming_the_marker() {
    let solid = rule_of("solid", 0.25);

    let message = failure_of(
        vec![place_at("lost_boulder", "ghost", [1.0; 3], 0.0)],
        &[("rock", &solid)],
    );

    let reason = message
        .strip_prefix("marker \"lost_boulder\": ")
        .unwrap_or_else(|| panic!("the marker comes first: {message:?}"));
    assert!(!reason.is_empty(), "{message:?}");
    assert!(reason.contains("ghost"), "{message:?}");
    assert_eq!(message.lines().count(), 1, "{message:?}");
}

#[test]
fn a_piece_past_the_rule_is_refused() {
    let solid = rule_of("solid", 0.25);
    let node = marker("too_far", Xform::default(), place_extras("rock", 2));

    let message = failure_of(vec![node], &[("rock", &solid)]);

    assert_names_marker(&message, "too_far");
}

#[test]
fn a_cosmetic_rule_is_refused() {
    let solid = rule_of("solid", 0.25);
    let grass = rule_of("none", 0.25);

    let message = failure_of(
        vec![place_at("turf", "grass", [1.0; 3], 0.0)],
        &[("grass", &grass), ("rock", &solid)],
    );

    assert_names_marker(&message, "turf");
}

macro_rules! refused_piece {
    ($($name:ident: $value:expr,)*) => {$(
        #[test]
        fn $name() {
            let solid = rule_of("solid", 0.25);
            let bad: Value = $value;
            let node = marker(
                "odd_piece",
                Xform::default(),
                json!({ "moho_scatter": "rock", "moho_piece": bad }),
            );

            let message = failure_of(vec![node], &[("rock", &solid)]);

            assert_names_marker(&message, "odd_piece");
        }
    )*};
}

refused_piece! {
    a_fractional_piece_is_refused: json!(1.5),
    a_word_for_a_piece_is_refused: json!("x"),
    a_negative_piece_is_refused: json!(-1),
    a_negative_piece_text_is_refused: json!("-1"),
    an_empty_piece_text_is_refused: json!(""),
    a_decimal_point_piece_is_refused: json!("1.0"),
    a_plus_signed_piece_is_refused: json!("+1"),
}

fn reason_of(id: &str, rules: &[(&str, &ScatterRule)]) -> moho_level::HandMarkerReason {
    HandMarkers::from_markers(
        &[level_marker(
            "probe",
            Vec3::new(1.0, 0.0, 1.0),
            Quat::IDENTITY,
            Vec3::ONE,
            &[("moho_scatter", id)],
        )],
        rules,
    )
    .expect_err("refused")
    .reason
}

#[test]
fn a_cosmetic_rule_id_is_refused_as_cosmetic() {
    let grass = rule_of("none", 0.25);

    let reason = reason_of("grass", &[("grass", &grass)]);

    assert_eq!(
        reason,
        moho_level::HandMarkerReason::CosmeticRule("grass".into())
    );
}

#[test]
fn a_cosmetic_rule_beside_a_gameplay_rule_is_still_cosmetic() {
    let solid = rule_of("solid", 0.25);
    let grass = rule_of("none", 0.25);

    let reason = reason_of("grass", &[("grass", &grass), ("rock", &solid)]);

    assert_eq!(
        reason,
        moho_level::HandMarkerReason::CosmeticRule("grass".into())
    );
}

#[test]
fn an_unknown_rule_id_is_refused_as_unknown() {
    let solid = rule_of("solid", 0.25);
    let grass = rule_of("none", 0.25);

    let alone = reason_of("ghost", &[]);
    let beside = reason_of("ghost", &[("grass", &grass), ("rock", &solid)]);

    let expected = moho_level::HandMarkerReason::UnknownRule("ghost".into());
    assert_eq!(alone, expected);
    assert_eq!(beside, expected);
}

macro_rules! refused_clear {
    ($($name:ident: $value:expr,)*) => {$(
        #[test]
        fn $name() {
            let solid = rule_of("solid", 0.25);
            let bad: Value = $value;
            let node = marker(
                "half_clear",
                Xform::default(),
                json!({ "moho_scatter_clear": bad }),
            );

            let message = failure_of(vec![node], &[("rock", &solid)]);

            assert_names_marker(&message, "half_clear");
        }
    )*};
}

refused_clear! {
    a_false_clear_is_refused: json!(false),
    a_word_for_a_clear_is_refused: json!("maybe"),
    a_number_for_a_clear_is_refused: json!(1),
    a_false_clear_text_is_refused: json!("false"),
}

#[test]
fn a_marker_that_places_and_clears_is_refused() {
    let solid = rule_of("solid", 0.25);
    let node = marker(
        "both",
        Xform::default(),
        json!({ "moho_scatter": "rock", "moho_scatter_clear": true }),
    );

    let message = failure_of(vec![node], &[("rock", &solid)]);

    assert_names_marker(&message, "both");
}

#[test]
fn a_place_marker_with_no_size_is_refused() {
    let solid = rule_of("solid", 0.25);
    let node = marker(
        "flat",
        xform([1.0, 0.0, 1.0], Quat::IDENTITY, [0.0; 3]),
        place_extras("rock", 0),
    );

    let message = failure_of(vec![node], &[("rock", &solid)]);

    assert_names_marker(&message, "flat");
}

#[test]
fn markers_with_other_extras_are_left_alone() {
    let solid = rule_of("solid", 0.25);
    let rules = [("rock", &solid)];
    let before = generated(&rules);

    let bake = baked(
        vec![
            marker("spawn_player", Xform::default(), json!({ "team": "red" })),
            Node {
                name: Some("bare".into()),
                ..Node::default()
            },
        ],
        &rules,
    );

    assert_eq!(bake.pieces, before);
}

fn level_marker(
    name: &str,
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
    extras: &[(&str, &str)],
) -> LevelMarker {
    LevelMarker {
        name: name.into(),
        position,
        rotation,
        scale,
        world: Mat4::from_scale_rotation_translation(scale, rotation, position),
        properties: extras
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>(),
    }
}

#[test]
fn a_clear_box_includes_its_faces_and_excludes_beyond() {
    let solid = rule_of("solid", 0.25);
    let hand = HandMarkers::from_markers(
        &[
            level_marker(
                "box",
                Vec3::new(1.0, 0.0, 0.0),
                Quat::IDENTITY,
                Vec3::splat(2.0),
                &[("moho_scatter_clear", "true")],
            ),
            level_marker(
                "rock",
                Vec3::new(10.0, 0.0, 4.0),
                Quat::IDENTITY,
                Vec3::ONE,
                &[("moho_scatter", "rock")],
            ),
        ],
        &[("rock", &solid)],
    )
    .expect("reads");

    assert!(hand.is_cleared(Vec3::new(1.0, 0.0, 0.0)));
    assert!(hand.is_cleared(Vec3::new(2.0, 0.0, 0.0)), "the +x face");
    assert!(hand.is_cleared(Vec3::new(0.0, 1.0, -1.0)), "an edge");
    assert!(!hand.is_cleared(Vec3::new(2.01, 0.0, 0.0)));
    assert!(!hand.is_cleared(Vec3::new(1.0, 1.01, 0.0)));
    assert!(!hand.is_cleared(Vec3::new(1.0, 0.0, -1.01)));
    assert_eq!(hand.pieces().len(), 1);
    assert!(
        !hand.is_cleared(Vec3::new(10.0, 0.0, 4.0)),
        "a place marker clears nothing"
    );
}

#[test]
fn a_turned_clear_box_is_tested_in_its_own_frame() {
    let turn = Quat::from_rotation_y(30_f32.to_radians());
    let hand = HandMarkers::from_markers(
        &[level_marker(
            "slant",
            Vec3::ZERO,
            turn,
            Vec3::new(4.0, 1.0, 1.0),
            &[("moho_scatter_clear", "true")],
        )],
        &[],
    )
    .expect("reads");

    assert!(
        hand.is_cleared(Vec3::new(1.299, 0.0, -0.75)),
        "on its long axis"
    );
    assert!(!hand.is_cleared(Vec3::new(1.299, 0.0, 0.75)), "off it");
}

#[test]
fn a_tilted_clear_box_is_tested_in_its_own_frame() {
    let tilt = Quat::from_rotation_x(45_f32.to_radians());
    let hand = HandMarkers::from_markers(
        &[level_marker(
            "ramp",
            Vec3::ZERO,
            tilt,
            Vec3::new(1.0, 1.0, 4.0),
            &[("moho_scatter_clear", "true")],
        )],
        &[],
    )
    .expect("reads");

    // Rx(45 deg) maps +Z to (0, -sin45, cos45): the long axis points down and forward.
    assert!(
        hand.is_cleared(Vec3::new(0.0, -1.2, 1.2)),
        "on the long axis"
    );
    assert!(!hand.is_cleared(Vec3::new(0.0, 1.2, 1.2)), "above it");
}

const ROCK_RULES: &str = r#"
[rock]
material = "stone"
density = 0.25
size = [0.8, 1.2]
interaction = "solid"
pieces = [{ model = "rock_a.glb" }, { model = "rock_b.glb" }]

[grass]
material = "stone"
density = 1.0
pieces = [{ model = "grass.glb" }]
"#;

const COSMETIC_ONLY: &str = r#"
[grass]
material = "stone"
density = 1.0
pieces = [{ model = "grass.glb" }]
"#;

struct Outcome {
    code: ExitCode,
    out: String,
    err: String,
}

struct Program {
    _level_dir: TempDir,
    content: TempDir,
    level: PathBuf,
}

impl Program {
    fn new(markers: Vec<Node>, rules: &str) -> Self {
        let (level_dir, level) = written(markers);
        let content = tempfile::tempdir().expect("temp dir");
        fs::write(content.path().join("scatter.toml"), rules).expect("write rules");
        Self {
            _level_dir: level_dir,
            content,
            level,
        }
    }

    fn bake_file(&self) -> PathBuf {
        self.level.with_file_name("level.scatter.bake")
    }

    fn run(&self) -> Outcome {
        let args = [
            self.level.to_str().expect("utf-8").to_owned(),
            self.content.path().to_str().expect("utf-8").to_owned(),
        ];
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run(&args, &mut out, &mut err);
        Outcome {
            code,
            out: String::from_utf8(out).expect("utf-8 stdout"),
            err: String::from_utf8(err).expect("utf-8 stderr"),
        }
    }
}

fn assert_marker_failure(program: &Program, name: &str) {
    let outcome = program.run();

    assert_eq!(outcome.code, ExitCode::from(1), "{:?}", outcome.err);
    assert_eq!(outcome.err.lines().count(), 1, "{:?}", outcome.err);
    assert!(outcome.err.ends_with('\n'), "{:?}", outcome.err);
    let prefix = format!(
        "bake_scatter: {}: marker \"{name}\": ",
        program.level.display()
    );
    assert!(outcome.err.starts_with(&prefix), "{:?}", outcome.err);
    assert!(outcome.out.is_empty(), "{:?}", outcome.out);
    assert!(
        !program.bake_file().exists(),
        "a failed bake writes nothing"
    );
}

#[test]
fn an_unknown_rule_fails_with_one_line() {
    let program = Program::new(
        vec![place_at("ghost_rock", "ghost", [1.0; 3], 0.0)],
        ROCK_RULES,
    );

    assert_marker_failure(&program, "ghost_rock");
}

#[test]
fn a_piece_past_the_rule_fails_with_one_line() {
    let node = marker("too_far", Xform::default(), place_extras("rock", 2));
    let program = Program::new(vec![node], ROCK_RULES);

    assert_marker_failure(&program, "too_far");
}

#[test]
fn a_cosmetic_rule_fails_with_one_line() {
    let program = Program::new(vec![place_at("turf", "grass", [1.0; 3], 0.0)], ROCK_RULES);

    assert_marker_failure(&program, "turf");
}

#[test]
fn a_place_marker_fails_when_there_is_no_gameplay_rule() {
    let program = Program::new(
        vec![place_at("lonely", "grass", [1.0; 3], 0.0)],
        COSMETIC_ONLY,
    );

    assert_marker_failure(&program, "lonely");
}

#[test]
fn a_clear_marker_alone_does_not_stop_a_level_with_no_gameplay_rule() {
    let program = Program::new(
        vec![clear_box("rubble", [0.0; 3], Quat::IDENTITY, [4.0; 3])],
        COSMETIC_ONLY,
    );

    let outcome = program.run();

    assert_eq!(outcome.code, ExitCode::SUCCESS, "{:?}", outcome.err);
    assert_eq!(outcome.out, "total 0\n");
    assert!(outcome.err.is_empty(), "{:?}", outcome.err);
}

#[test]
fn rule_counts_include_hand_pieces() {
    let bare = Program::new(vec![], ROCK_RULES);
    let placed = Program::new(
        vec![
            place_at("one", "rock", [1.0, 0.0, 1.0], 0.0),
            place_at("two", "rock", [-3.0, 0.0, 2.0], 1.0),
        ],
        ROCK_RULES,
    );
    let plain = bare.run();
    assert_eq!(plain.code, ExitCode::SUCCESS, "{:?}", plain.err);
    let generated_count: usize = plain
        .out
        .lines()
        .find_map(|line| line.strip_prefix("rule rock "))
        .expect("a rock line")
        .parse()
        .expect("a count");
    assert!(generated_count > 0);

    let outcome = placed.run();

    assert_eq!(outcome.code, ExitCode::SUCCESS, "{:?}", outcome.err);
    assert_eq!(
        outcome.out,
        format!(
            "rule rock {}\ntotal {}\n",
            generated_count + 2,
            generated_count + 2
        )
    );
    assert!(outcome.err.is_empty(), "{:?}", outcome.err);
    let stored = load(&placed.level).expect("loads").scatter.expect("bake");
    assert_eq!(stored.pieces.len(), generated_count + 2);
}

fn clear_marker_reading(
    position: Vec3,
    rotation: Quat,
    scale: Vec3,
) -> Result<HandMarkers, HandMarkerError> {
    HandMarkers::from_markers(
        &[level_marker(
            "odd_box",
            position,
            rotation,
            scale,
            &[("moho_scatter_clear", "true")],
        )],
        &[],
    )
}

fn assert_bad_scale(result: Result<HandMarkers, HandMarkerError>) {
    let error = result.expect_err("refused");
    assert_eq!(error.marker, "odd_box");
    assert_eq!(error.reason, moho_level::HandMarkerReason::BadScale);
}

macro_rules! refused_clear_size {
    ($($name:ident: ($position:expr, $rotation:expr, $scale:expr),)*) => {$(
        #[test]
        fn $name() {
            assert_bad_scale(clear_marker_reading($position, $rotation, $scale));
        }
    )*};
}

refused_clear_size! {
    a_clear_box_with_a_flat_axis_is_refused: (Vec3::ZERO, Quat::IDENTITY, Vec3::new(0.0, 1.0, 1.0)),
    a_clear_box_with_a_flat_last_axis_is_refused: (Vec3::ZERO, Quat::IDENTITY, Vec3::new(1.0, 1.0, 0.0)),
    a_clear_box_with_a_nan_scale_is_refused: (Vec3::ZERO, Quat::IDENTITY, Vec3::new(1.0, f32::NAN, 1.0)),
    a_clear_box_with_an_infinite_scale_is_refused: (Vec3::ZERO, Quat::IDENTITY, Vec3::new(1.0, 1.0, f32::INFINITY)),
    a_clear_box_with_a_nan_rotation_is_refused: (Vec3::ZERO, Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0), Vec3::ONE),
    a_clear_box_with_an_infinite_position_is_refused: (Vec3::new(f32::INFINITY, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE),
}

/// A clear marker with `world` as the loader would report it: the other fields its closest fit.
fn clear_marker_at(world: Mat4) -> Result<HandMarkers, HandMarkerError> {
    let (scale, rotation, position) = world.to_scale_rotation_translation();
    let mut marker = level_marker(
        "odd_box",
        position,
        rotation,
        scale.abs(),
        &[("moho_scatter_clear", "true")],
    );
    marker.world = world;
    HandMarkers::from_markers(&[marker], &[])
}

#[test]
fn a_clear_box_flattened_by_its_parent_is_refused() {
    let tipped = Mat4::from_rotation_x(45_f32.to_radians()) * Mat4::from_scale(Vec3::splat(4.0));

    assert_bad_scale(clear_marker_at(
        Mat4::from_scale(Vec3::new(1.0, 1.0, 0.0)) * tipped,
    ));
}

#[test]
fn a_clear_box_flattened_between_two_turns_is_refused_despite_rounding() {
    let flat = Mat4::from_rotation_y(0.7)
        * Mat4::from_rotation_x(0.4)
        * Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0))
        * Mat4::from_rotation_z(0.9)
        * Mat4::from_rotation_x(1.1)
        * Mat4::from_scale(Vec3::splat(100.0));
    assert!(flat.determinant() != 0.0, "rounding hides the flat axis");

    assert_bad_scale(clear_marker_at(flat));
}

#[test]
fn a_thin_slanted_clear_box_still_clears() {
    let thin = Mat4::from_scale(Vec3::new(1.0, 1.0, 0.001))
        * Mat4::from_rotation_x(45_f32.to_radians())
        * Mat4::from_scale(Vec3::splat(4.0));

    let hand = clear_marker_at(thin).expect("reads");

    assert!(hand.is_cleared(Vec3::new(1.0, 1.0, 0.0)));
    assert!(!hand.is_cleared(Vec3::new(1.0, 1.0, 0.01)));
}

#[test]
fn a_clear_box_flattened_by_its_parent_in_the_level_fails_the_bake() {
    let mut scene = stone_scene();
    let child = scene.nodes.len();
    scene.nodes.push(clear_box(
        "flat_box",
        [0.0; 3],
        Quat::from_rotation_x(45_f32.to_radians()),
        [4.0; 3],
    ));
    scene.roots.push(scene.nodes.len());
    scene.nodes.push(Node {
        xform: xform([0.0; 3], Quat::IDENTITY, [1.0, 1.0, 0.0]),
        children: vec![child],
        ..Node::default()
    });
    let (_dir, path) = write_glb(&scene);
    let solid = rule_of("solid", 0.25);

    let error = try_bake_of(&path, &[("rock", &solid)], SEED).expect_err("refused");

    assert_names_marker(&error.to_string(), "flat_box");
    assert_eq!(error.reason, moho_level::HandMarkerReason::BadScale);
}

#[test]
fn a_zero_scale_clear_marker_fails_the_bake_with_one_line() {
    let node = clear_box("flat_box", [0.0; 3], Quat::IDENTITY, [0.0, 1.0, 1.0]);
    let program = Program::new(vec![node], ROCK_RULES);

    assert_marker_failure(&program, "flat_box");
}

#[test]
fn a_zero_scale_clear_marker_fails_with_no_gameplay_rule_too() {
    let node = clear_box("flat_box", [0.0; 3], Quat::IDENTITY, [1.0, 1.0, 0.0]);
    let program = Program::new(vec![node], COSMETIC_ONLY);

    assert_marker_failure(&program, "flat_box");
}

fn place_reading(position: Vec3) -> Result<HandMarkers, HandMarkerError> {
    let solid = rule_of("solid", 0.25);
    HandMarkers::from_markers(
        &[level_marker(
            "far_rock",
            position,
            Quat::IDENTITY,
            Vec3::ONE,
            &[("moho_scatter", "rock")],
        )],
        &[("rock", &solid)],
    )
}

macro_rules! refused_place_position {
    ($($name:ident: $position:expr,)*) => {$(
        #[test]
        fn $name() {
            let error = place_reading($position).expect_err("refused");

            assert_eq!(error.marker, "far_rock");
            assert_eq!(error.reason, moho_level::HandMarkerReason::OutOfBounds);
            assert!(error.to_string().contains("8192"), "{error}");
        }
    )*};
}

refused_place_position! {
    a_place_marker_a_billion_metres_east_is_refused: Vec3::new(1.0e9, 0.0, 0.0),
    a_place_marker_a_billion_metres_south_is_refused: Vec3::new(0.0, 0.0, -1.0e9),
    a_place_marker_at_the_far_edge_is_refused: Vec3::new(8192.0, 0.0, 0.0),
    a_place_marker_past_the_far_z_edge_is_refused: Vec3::new(0.0, 0.0, 8192.0),
    a_place_marker_before_the_near_edge_is_refused: Vec3::new(-8192.5, 0.0, 0.0),
}

#[test]
fn a_place_marker_at_a_nan_position_is_refused_as_a_bad_transform() {
    let error = place_reading(Vec3::new(f32::NAN, 0.0, 0.0)).expect_err("refused");

    assert_eq!(error.marker, "far_rock");
    assert_eq!(error.reason, moho_level::HandMarkerReason::BadScale);
}

#[test]
fn a_place_marker_of_zero_scale_with_a_sound_rotation_is_refused() {
    let solid = rule_of("solid", 0.25);
    let marker = level_marker(
        "speck",
        Vec3::ZERO,
        Quat::IDENTITY,
        Vec3::ZERO,
        &[("moho_scatter", "rock")],
    );

    let error = HandMarkers::from_markers(&[marker], &[("rock", &solid)]).expect_err("refused");

    assert_eq!(error.marker, "speck");
    assert_eq!(error.reason, moho_level::HandMarkerReason::BadScale);
}

#[test]
fn a_place_marker_just_inside_the_range_is_kept_in_its_end_cell() {
    let near = place_reading(Vec3::new(-8192.0, 0.0, 8191.5)).expect("reads");
    let far = place_reading(Vec3::new(8191.5, 0.0, -8192.0)).expect("reads");

    assert_eq!(near.pieces()[0].cell, CellCoord { x: -512, z: 511 });
    assert_eq!(far.pieces()[0].cell, CellCoord { x: 511, z: -512 });
}

#[test]
fn a_place_marker_out_of_range_fails_the_bake_with_one_line() {
    let program = Program::new(
        vec![place_at("far_rock", "rock", [1.0e9, 0.0, 0.0], 0.0)],
        ROCK_RULES,
    );

    assert_marker_failure(&program, "far_rock");
}

fn numbered_rules(count: usize) -> Vec<(String, ScatterRule)> {
    let rule = rule_of("solid", 0.25);
    (0..count)
        .map(|index| (format!("r{index:05}"), rule.clone()))
        .collect()
}

fn read_rule_among(count: usize, id: &str) -> Result<HandMarkers, HandMarkerError> {
    let owned = numbered_rules(count);
    let rules: Vec<(&str, &ScatterRule)> = owned
        .iter()
        .map(|(name, rule)| (name.as_str(), rule))
        .collect();
    HandMarkers::from_markers(
        &[level_marker(
            "deep_rock",
            Vec3::new(1.0, 0.0, 1.0),
            Quat::IDENTITY,
            Vec3::ONE,
            &[("moho_scatter", id)],
        )],
        &rules,
    )
}

#[test]
fn a_rule_past_the_65536th_is_refused_not_a_panic() {
    let error = read_rule_among(65_537, "r65536").expect_err("refused");

    assert_eq!(error.marker, "deep_rock");
    assert_eq!(
        error.reason,
        moho_level::HandMarkerReason::RuleIndexOverflow("r65536".into())
    );
}

#[test]
fn the_65536th_rule_is_still_placeable() {
    let hand = read_rule_among(65_537, "r65535").expect("reads");

    assert_eq!(hand.pieces()[0].rule, 65_535);
}

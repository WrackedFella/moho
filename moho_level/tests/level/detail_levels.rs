use std::path::PathBuf;

use glam::{Affine3A, Vec3};
use moho_level::{DetailLevel, LevelErrorKind, Model, load_model};
use moho_physics::{HitTag, PhysicsWorld, RayQuery};
use moho_render_api::{WorldMesh, WorldMeshId};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{Node, Scene, Xform, cube_prim, floor_prim, write_gltf};

fn named(name: &str, mesh: Option<usize>, children: Vec<usize>) -> Node {
    Node {
        name: Some(name.to_owned()),
        mesh,
        children,
        ..Node::default()
    }
}

/// A root node `model` with one cube-bearing child per name, in order: node `i + 1` is
/// `names[i]` and carries mesh `i`.
fn group_scene(names: &[&str]) -> Scene {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()]; names.len()];
    scene.nodes = vec![named("model", None, (1..=names.len()).collect())];
    for (i, name) in names.iter().enumerate() {
        scene.nodes.push(named(name, Some(i), Vec::new()));
    }
    scene.roots = vec![0];
    scene
}

fn load_group(names: &[&str]) -> (TempDir, Model) {
    let (dir, path) = write_gltf(&group_scene(names));
    let model = load_model(&path).expect("the group loads");
    (dir, model)
}

/// The `(base, reason)` of the detail-level error loading `scene` must fail with.
fn detail_error(scene: &Scene) -> (String, String) {
    let (_dir, path) = write_gltf(scene);
    let err = load_model(&path).expect_err("the group is refused");
    assert_eq!(err.path(), path);
    match err.kind() {
        LevelErrorKind::DetailLevels { base, reason } => (base.clone(), reason.clone()),
        other => panic!("expected DetailLevels, got {other:?}"),
    }
}

/// The switch of a level past level 0.
fn switch(levels: &[DetailLevel], level: usize) -> f32 {
    levels[level]
        .switch_size
        .unwrap_or_else(|| panic!("level {level} has a switch: {levels:?}"))
}

fn mesh_ids(model: &Model, level: usize) -> Vec<usize> {
    let mut ids: Vec<usize> = model
        .placements_at(Affine3A::IDENTITY, level)
        .map(|(mesh, _)| mesh)
        .collect();
    ids.sort_unstable();
    ids
}

fn node_names(model: &Model, level: usize) -> Vec<String> {
    let mut names: Vec<String> = model
        .placements_at(Affine3A::IDENTITY, level)
        .map(|(mesh, _)| {
            model.nodes()[model.meshes()[mesh].node]
                .name
                .clone()
                .expect("every node in the fixture is named")
        })
        .collect();
    names.sort();
    names
}

#[test]
fn three_lod_nodes_load_as_three_levels() {
    let (_dir, model) = load_group(&["rock_lod0", "rock_lod1", "rock_lod2"]);

    let levels = model.detail_levels();

    assert_eq!(levels.len(), 3);
    assert!((switch(levels, 1) - 0.10).abs() < 1e-6, "{levels:?}");
    assert!((switch(levels, 2) - 0.04).abs() < 1e-6, "{levels:?}");
    assert_eq!(mesh_ids(&model, 0), vec![0]);
    assert_eq!(mesh_ids(&model, 1), vec![1]);
    assert_eq!(mesh_ids(&model, 2), vec![2]);
}

#[test]
fn only_level_zero_has_no_switch() {
    let (_dir, model) = load_group(&["rock_lod0", "rock_lod1", "rock_lod2"]);

    let switches: Vec<Option<f32>> = model
        .detail_levels()
        .iter()
        .map(|level| level.switch_size)
        .collect();

    assert_eq!(switches.len(), 3);
    assert_eq!(switches[0], None);
    assert!(switches[1..].iter().all(Option::is_some), "{switches:?}");
}

#[test]
fn placements_of_a_model_with_levels_yield_level_zero_only() {
    let (_dir, model) = load_group(&["rock_lod0", "rock_lod1", "rock_lod2"]);

    let at_root: Vec<usize> = model
        .placements(Affine3A::IDENTITY)
        .map(|(mesh, _)| mesh)
        .collect();

    assert_eq!(at_root, vec![0]);
}

#[test]
fn posed_placements_at_the_rest_pose_equal_placements_for_a_model_with_levels() {
    let (_dir, model) = load_group(&["rock_lod0", "rock_lod1", "rock_lod2"]);
    let root = Affine3A::from_translation(Vec3::new(1.0, 2.0, 3.0));
    let pose = model.rest_pose();

    let placed: Vec<_> = model.placements(root).collect();
    let posed: Vec<_> = model.posed_placements(root, &pose).collect();

    assert_eq!(placed.len(), 1);
    assert_eq!(posed, placed);
}

/// A plain model `base` (mesh 0) with an empty `socket` node under it.
fn socket_model() -> (TempDir, Model) {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()]];
    scene.nodes = vec![
        named("base", Some(0), vec![1]),
        named("socket", None, Vec::new()),
    ];
    scene.roots = vec![0];
    let (dir, path) = write_gltf(&scene);
    (dir, load_model(&path).expect("model loads"))
}

#[test]
fn an_assembly_with_a_model_with_levels_as_root_places_level_zero_only() {
    let (_dir, rock) = load_group(&["rock_lod0", "rock_lod1", "rock_lod2"]);
    let models = [rock];
    let lookup = |key: usize| &models[key];
    let assembly = moho_level::Assembly::new(0);
    let root = Affine3A::from_translation(Vec3::new(4.0, 0.0, 0.0));
    let pose = models[0].rest_pose();

    let placed = assembly.placements(&lookup, root);
    let posed = assembly.posed_placements(&lookup, root, &pose);

    let meshes: Vec<usize> = placed.iter().map(|p| p.1).collect();
    assert_eq!(meshes, vec![0]);
    assert_eq!(posed, placed);
}

#[test]
fn an_assembly_with_a_model_with_levels_as_a_part_places_level_zero_only() {
    let (_dir_a, base) = socket_model();
    let (_dir_b, rock) = load_group(&["rock_lod0", "rock_lod1", "rock_lod2"]);
    let models = [base, rock];
    let lookup = |key: usize| &models[key];
    let mut assembly = moho_level::Assembly::new(0);
    assembly
        .attach(
            &lookup,
            "socket",
            moho_level::Assembly::new(1),
            Affine3A::IDENTITY,
        )
        .expect("the socket exists");

    let placed = assembly.placements(&lookup, Affine3A::IDENTITY);

    let meshes: Vec<(usize, usize)> = placed.iter().map(|p| (p.0, p.1)).collect();
    assert_eq!(meshes, vec![(0, 0), (1, 0)]);
}

#[test]
fn a_fourth_level_defaults_to_the_geometric_switch() {
    let (_dir, model) = load_group(&["rock_lod0", "rock_lod1", "rock_lod2", "rock_lod3"]);

    let levels = model.detail_levels();

    assert_eq!(levels.len(), 4);
    assert!((switch(levels, 3) - 0.016).abs() < 1e-6, "{levels:?}");
}

#[test]
fn eight_levels_load() {
    let names: Vec<String> = (0..8).map(|n| format!("rock_lod{n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();

    let (_dir, model) = load_group(&names);

    assert_eq!(model.detail_levels().len(), 8);
}

#[test]
fn a_ninth_level_is_refused() {
    let names: Vec<String> = (0..9).map(|n| format!("rock_lod{n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();

    let (base, reason) = detail_error(&group_scene(&names));

    assert_eq!(base, "rock");
    assert!(reason.contains('8'), "the level past 7 is named: {reason}");
}

#[test]
fn a_level_past_the_last_clamps_to_the_coarsest() {
    let (_dir, model) = load_group(&["rock_lod0", "rock_lod1", "rock_lod2"]);

    assert_eq!(mesh_ids(&model, 3), vec![2]);
    assert_eq!(mesh_ids(&model, 100), vec![2]);
    assert_eq!(mesh_ids(&model, usize::MAX), vec![2]);
}

/// A cube at x = 3 and the 20 m floor at x = 4, no `_lodN` nodes.
fn cube_and_floor_path() -> (TempDir, PathBuf) {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()], vec![floor_prim(0.0)]];
    scene.nodes = vec![
        Node {
            xform: Xform::translate([3.0, 0.0, 0.0]),
            ..named("cube", Some(0), Vec::new())
        },
        Node {
            xform: Xform::translate([4.0, 0.0, 0.0]),
            ..named("floor", Some(1), Vec::new())
        },
    ];
    scene.roots = vec![0, 1];
    write_gltf(&scene)
}

#[test]
fn a_model_without_lods_loads_as_before() {
    let (_dir, path) = cube_and_floor_path();
    let root = Affine3A::from_translation(Vec3::new(0.0, 4.0, 0.0));

    let model = load_model(&path).expect("model loads");

    assert!(model.detail_levels().is_empty());
    let placed: Vec<_> = model.placements(root).collect();
    assert_eq!(placed.len(), 2);
    assert_eq!((placed[0].0, placed[1].0), (0, 1));
    assert!(placed[0].1.abs_diff_eq(
        root * Affine3A::from_translation(Vec3::new(3.0, 0.0, 0.0)),
        1e-5
    ));
    assert!(placed[1].1.abs_diff_eq(
        root * Affine3A::from_translation(Vec3::new(4.0, 0.0, 0.0)),
        1e-5
    ));
}

#[test]
fn a_level_of_a_model_without_lods_places_every_mesh() {
    let (_dir, path) = cube_and_floor_path();
    let model = load_model(&path).expect("model loads");

    for level in [0, 1, 7] {
        assert_eq!(mesh_ids(&model, level), vec![0, 1], "level {level}");
    }
}

/// Bounds are the AABB centre of every mesh's vertices in model space, and the largest
/// distance from it to a vertex. The cube spans x 2.5..3.5, y and z -0.5..0.5; the floor
/// spans x -6..14, y 0, z -10..10. The box is x -6..14, y -0.5..0.5, z -10..10: centre
/// (4, 0, 0); the farthest vertices are the floor corners, sqrt(10^2 + 10^2) away.
#[test]
fn the_bounds_of_a_model_without_lods_cover_every_mesh() {
    let (_dir, path) = cube_and_floor_path();

    let model = load_model(&path).expect("model loads");

    let bounds = model.bounds();
    assert!(
        bounds.centre.abs_diff_eq(Vec3::new(4.0, 0.0, 0.0), 1e-3),
        "{bounds:?}"
    );
    assert!(
        (bounds.radius - 200.0_f32.sqrt()).abs() < 1e-3,
        "{bounds:?}"
    );
}

#[test]
fn a_gap_is_refused() {
    let (base, reason) = detail_error(&group_scene(&["rock_lod0", "rock_lod2"]));

    assert_eq!(base, "rock");
    assert!(reason.contains('1'), "the missing level is named: {reason}");
}

#[test]
fn a_missing_lod0_is_refused() {
    let (base, reason) = detail_error(&group_scene(&["rock_lod1", "rock_lod2"]));

    assert_eq!(base, "rock");
    assert!(reason.contains('0'), "the missing level is named: {reason}");
}

#[test]
fn a_duplicate_level_is_refused() {
    let (base, reason) = detail_error(&group_scene(&["rock_lod0", "rock_lod1", "rock_lod1"]));

    assert_eq!(base, "rock");
    assert!(reason.contains('1'), "the duplicate is named: {reason}");
}

#[test]
fn a_second_group_is_refused() {
    let (base, reason) = detail_error(&group_scene(&[
        "rock_lod0",
        "rock_lod1",
        "tree_lod0",
        "tree_lod1",
    ]));

    assert!(base == "rock" || base == "tree", "base {base}");
    assert!(
        reason.contains("rock") && reason.contains("tree"),
        "the error names both groups: {reason}"
    );
}

#[test]
fn a_group_split_across_parents_is_refused() {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()]; 2];
    scene.nodes = vec![
        named("model", None, vec![1, 2]),
        named("left", None, vec![3]),
        named("right", None, vec![4]),
        named("rock_lod0", Some(0), Vec::new()),
        named("rock_lod1", Some(1), Vec::new()),
    ];
    scene.roots = vec![0];

    let (base, _reason) = detail_error(&scene);

    assert_eq!(base, "rock");
}

#[test]
fn extras_set_the_switch() {
    let mut scene = group_scene(&["rock_lod0", "rock_lod1", "rock_lod2"]);
    scene.nodes[2].extras = Some(json!({ "moho_switch": 0.25 }));
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    let levels = model.detail_levels();
    assert_eq!(levels.len(), 3);
    assert!((switch(levels, 1) - 0.25).abs() < 1e-6, "{levels:?}");
    assert!(
        (switch(levels, 2) - 0.04).abs() < 1e-6,
        "a level without extras keeps its default: {levels:?}"
    );
}

/// Three levels with `moho_switch` set on level 1 and level 2 (`None` leaves the default).
fn switch_scene(level1: Option<Value>, level2: Option<Value>) -> Scene {
    let mut scene = group_scene(&["rock_lod0", "rock_lod1", "rock_lod2"]);
    scene.nodes[2].extras = level1.map(|v| json!({ "moho_switch": v }));
    scene.nodes[3].extras = level2.map(|v| json!({ "moho_switch": v }));
    scene
}

#[test]
fn a_switch_that_is_not_a_number_is_refused() {
    let (base, reason) = detail_error(&switch_scene(Some(json!("far")), None));

    assert_eq!(base, "rock");
    assert!(reason.contains("moho_switch"), "{reason}");
}

fn two_level_switch_scene(value: serde_json::Value) -> Scene {
    let mut scene = group_scene(&["rock_lod0", "rock_lod1"]);
    scene.nodes[2].extras = Some(json!({ "moho_switch": value }));
    scene
}

#[test]
fn a_last_level_switch_of_zero_is_refused() {
    let (base, reason) = detail_error(&two_level_switch_scene(json!(0.0)));

    assert_eq!(base, "rock");
    assert!(reason.contains("moho_switch"), "{reason}");
}

#[test]
fn a_last_level_switch_that_underflows_or_overflows_is_refused() {
    for value in [json!(1e-50), json!(1e300)] {
        let (base, reason) = detail_error(&two_level_switch_scene(value.clone()));

        assert_eq!(base, "rock", "{value}");
        assert!(reason.contains("moho_switch"), "{value}: {reason}");
    }
}

#[test]
fn a_default_switch_not_below_a_small_explicit_finer_one_follows_it() {
    let (_dir, path) = write_gltf(&switch_scene(Some(json!(0.01)), None));

    let model = load_model(&path).expect("a default never fails the strict check");

    let levels = model.detail_levels();
    assert!((switch(levels, 1) - 0.01).abs() < 1e-7, "{levels:?}");
    assert!((switch(levels, 2) - 0.004).abs() < 1e-7, "{levels:?}");
}

#[test]
fn a_default_switch_equal_to_the_finer_one_follows_it() {
    // The very f32 the loader computes as level 2's default, written as level 1's switch.
    let default = 0.10_f32 * 0.4_f32.powi(1);
    let (_dir, path) = write_gltf(&switch_scene(Some(json!(f64::from(default))), None));

    let model = load_model(&path).expect("a default never fails the strict check");

    let levels = model.detail_levels();
    assert_eq!(switch(levels, 1), default, "{levels:?}");
    assert!(switch(levels, 2) < default, "{levels:?}");
    assert!(
        (switch(levels, 2) - 0.4 * default).abs() < 1e-9,
        "{levels:?}"
    );
}

#[test]
fn a_default_switch_already_below_the_finer_one_is_kept() {
    let (_dir, path) = write_gltf(&switch_scene(Some(json!(0.05)), None));

    let model = load_model(&path).expect("model loads");

    assert!((switch(model.detail_levels(), 2) - 0.04).abs() < 1e-7);
}

#[test]
fn a_negative_or_zero_switch_is_refused() {
    for bad in [-0.1, 0.0] {
        let (base, reason) = detail_error(&switch_scene(Some(json!(bad)), None));

        assert_eq!(base, "rock", "switch {bad}");
        assert!(reason.contains("moho_switch"), "switch {bad}: {reason}");
    }
}

#[test]
fn a_switch_equal_to_the_finer_levels_is_refused() {
    let (base, reason) = detail_error(&switch_scene(Some(json!(0.05)), Some(json!(0.05))));

    assert_eq!(base, "rock");
    assert!(reason.contains("moho_switch"), "{reason}");
}

#[test]
fn a_switch_greater_than_the_finer_levels_is_refused() {
    let (base, reason) = detail_error(&switch_scene(Some(json!(0.05)), Some(json!(0.06))));

    assert_eq!(base, "rock");
    assert!(reason.contains("moho_switch"), "{reason}");
}

#[test]
fn a_switch_above_the_finer_levels_default_is_refused() {
    let (base, _reason) = detail_error(&switch_scene(None, Some(json!(0.2))));

    assert_eq!(base, "rock");
}

#[test]
fn shared_meshes_are_in_every_level() {
    let mut scene = group_scene(&["rock_lod0", "rock_lod1", "rock_lod2"]);
    scene.meshes.push(vec![floor_prim(0.0)]);
    scene.nodes.push(named("moss", Some(3), Vec::new()));
    scene.nodes[0].children.push(4);
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    assert_eq!(model.detail_levels().len(), 3);
    for level in 0..3 {
        assert_eq!(
            node_names(&model, level),
            vec!["moss".to_owned(), format!("rock_lod{level}")],
            "level {level}"
        );
    }
}

#[test]
fn a_levels_subtree_meshes_belong_to_that_level() {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()]; 4];
    scene.nodes = vec![
        named("model", None, vec![1, 2]),
        named("rock_lod0", Some(0), Vec::new()),
        named("rock_lod1", Some(1), vec![3, 4]),
        named("pebble", Some(2), Vec::new()),
        named("grit", Some(3), Vec::new()),
    ];
    scene.roots = vec![0];
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    assert_eq!(model.detail_levels().len(), 2);
    assert_eq!(node_names(&model, 0), vec!["rock_lod0".to_owned()]);
    assert_eq!(
        node_names(&model, 1),
        vec![
            "grit".to_owned(),
            "pebble".to_owned(),
            "rock_lod1".to_owned()
        ]
    );
}

#[test]
fn names_that_are_not_exactly_base_lod_n_are_ordinary_nodes() {
    let names = [
        "rock_lod01",
        "_lod0",
        "rock_lod",
        "rock_lodx",
        "rock_LOD0",
        "rock_lod1x",
    ];

    let (_dir, model) = load_group(&names);

    assert!(model.detail_levels().is_empty());
    assert_eq!(mesh_ids(&model, 0), (0..names.len()).collect::<Vec<_>>());
    let placed: Vec<usize> = model
        .placements(Affine3A::IDENTITY)
        .map(|(mesh, _)| mesh)
        .collect();
    assert_eq!(placed, (0..names.len()).collect::<Vec<_>>());
}

#[test]
fn a_mesh_on_the_level_node_itself_belongs_to_that_level() {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()]; 3];
    scene.nodes = vec![
        named("model", None, vec![1, 2]),
        named("rock_lod0", Some(0), Vec::new()),
        named("rock_lod1", Some(1), vec![3]),
        named("chip", Some(2), Vec::new()),
    ];
    scene.roots = vec![0];
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    assert_eq!(node_names(&model, 0), vec!["rock_lod0".to_owned()]);
    assert!(node_names(&model, 1).contains(&"rock_lod1".to_owned()));
    assert!(!node_names(&model, 0).contains(&"rock_lod1".to_owned()));
}

#[test]
fn a_group_nested_under_another_groups_level_is_a_second_group() {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()]; 4];
    scene.nodes = vec![
        named("model", None, vec![1, 2]),
        named("rock_lod0", Some(0), vec![3, 4]),
        named("rock_lod1", Some(1), Vec::new()),
        named("tree_lod0", Some(2), Vec::new()),
        named("tree_lod1", Some(3), Vec::new()),
    ];
    scene.roots = vec![0];

    let (_base, reason) = detail_error(&scene);

    assert!(
        reason.contains("rock") && reason.contains("tree"),
        "the error names both groups: {reason}"
    );
}

fn level_zero_switch_error(value: Value) -> (String, String) {
    let mut scene = group_scene(&["rock_lod0", "rock_lod1"]);
    scene.nodes[1].extras = Some(json!({ "moho_switch": value }));
    detail_error(&scene)
}

#[test]
fn a_malformed_switch_on_level_zero_fails_the_load() {
    for malformed in [json!("far"), json!(-1.0)] {
        let (base, reason) = level_zero_switch_error(malformed.clone());

        assert_eq!(base, "rock", "{malformed}");
        assert!(
            reason.contains("finest") && reason.contains("moho_switch"),
            "{malformed}: {reason}"
        );
    }
}

#[test]
fn a_well_formed_switch_on_level_zero_fails_the_load() {
    let (base, reason) = level_zero_switch_error(json!(0.5));

    assert_eq!(base, "rock");
    assert!(
        reason.contains("finest") && reason.contains("moho_switch"),
        "{reason}"
    );
}

#[test]
fn a_near_miss_sibling_of_a_real_group_fails_the_load() {
    for near_miss in [
        "rock_lod01",
        "rock_LOD0",
        "rock_lod1x",
        "rock_lod8",
        "Rock_lod2",
    ] {
        let (base, reason) = detail_error(&group_scene(&["rock_lod0", "rock_lod1", near_miss]));

        assert_eq!(base, "rock", "{near_miss}");
        assert!(reason.contains(near_miss), "{near_miss}: {reason}");
    }
}

#[test]
fn a_switch_on_level_zero_fails_the_load_in_any_node_order_or_group_size() {
    let mut reversed = group_scene(&["rock_lod1", "rock_lod0"]);
    reversed.nodes[2].extras = Some(json!({ "moho_switch": 0.5 }));
    let mut lone = group_scene(&["rock_lod0"]);
    lone.nodes[1].extras = Some(json!({ "moho_switch": 0.5 }));

    for scene in [reversed, lone] {
        let (base, reason) = detail_error(&scene);

        assert_eq!(base, "rock");
        assert!(reason.contains("finest"), "{reason}");
    }
}

#[test]
fn near_misses_with_no_digit_or_a_collider_in_the_middle_fail_the_load() {
    for near_miss in [
        "rock_lod",
        "rock_lodx",
        "rock_lod_x",
        "rock_lod_collider2",
        "rock_lod1_collider_x",
    ] {
        let (base, reason) = detail_error(&group_scene(&["rock_lod0", "rock_lod1", near_miss]));

        assert_eq!(base, "rock", "{near_miss}");
        assert!(reason.contains(near_miss), "{near_miss}: {reason}");
    }
}

#[test]
fn a_near_miss_is_matched_without_regard_to_the_case_of_the_base() {
    let (base, reason) = detail_error(&group_scene(&["Rock_lod0", "Rock_lod1", "rock_LOD1x"]));

    assert_eq!(base, "Rock");
    assert!(reason.contains("rock_LOD1x"), "{reason}");
}

#[test]
fn collider_named_siblings_of_a_real_group_load_beside_it() {
    let (_dir, model) = load_group(&[
        "rock_lod0",
        "rock_lod1",
        "rock_lod_collider",
        "rock_lod0_collider",
    ]);

    assert_eq!(model.detail_levels().len(), 2);
}

#[test]
fn a_near_miss_under_a_different_parent_than_the_group_loads() {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()]; 3];
    scene.nodes = vec![
        named("model", None, vec![1, 2, 3]),
        named("rock_lod0", Some(0), Vec::new()),
        named("rock_lod1", Some(1), Vec::new()),
        named("holder", None, vec![4]),
        named("rock_lod01", Some(2), Vec::new()),
    ];
    scene.roots = vec![0];
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    assert_eq!(model.detail_levels().len(), 2);
}

#[test]
fn a_null_switch_on_level_zero_fails_the_load() {
    let (base, reason) = level_zero_switch_error(Value::Null);

    assert_eq!(base, "rock");
    assert!(reason.contains("finest"), "{reason}");
}

#[test]
fn a_near_miss_named_child_of_a_level_node_loads() {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()]; 3];
    scene.nodes = vec![
        named("model", None, vec![1, 2]),
        named("rock_lod0", Some(0), Vec::new()),
        named("rock_lod1", Some(1), vec![3]),
        named("rock_lod0x", Some(2), Vec::new()),
    ];
    scene.roots = vec![0];
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    assert_eq!(model.detail_levels().len(), 2);
}

#[test]
fn a_non_ascii_digit_level_sibling_of_a_real_group_fails_the_load() {
    let near_miss = "rock_lod\u{663}";

    let (base, reason) = detail_error(&group_scene(&["rock_lod0", "rock_lod1", near_miss]));

    assert_eq!(base, "rock");
    assert!(reason.contains(near_miss), "{reason}");
}

#[test]
fn a_sibling_of_a_longer_base_beside_a_group_is_not_a_near_miss() {
    let (_dir, model) = load_group(&["rock_lod0", "rock_lod1", "rocky_lod1x"]);

    assert_eq!(model.detail_levels().len(), 2);
}

#[test]
fn a_group_of_one_level_loads_and_draws_level_zero_and_the_shared_meshes() {
    let mut scene = group_scene(&["rock_lod0"]);
    scene.meshes.push(vec![floor_prim(0.0)]);
    scene.nodes.push(named("moss", Some(1), Vec::new()));
    scene.nodes[0].children.push(2);
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    assert_eq!(model.detail_levels().len(), 1);
    for level in [0, 1, 7, usize::MAX] {
        assert_eq!(
            node_names(&model, level),
            vec!["moss".to_owned(), "rock_lod0".to_owned()],
            "level {level}"
        );
    }
}

#[test]
fn the_bounds_of_a_flat_model_keep_its_plane() {
    let mut scene = Scene::with_meshes(vec![vec![floor_prim(0.0)]]);
    scene.nodes[0].xform = Xform::Trs {
        t: [5.0, 0.0, 0.0],
        r: [0.0, 0.0, 0.0, 1.0],
        s: [0.0, 1.0, 1.0],
    };
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    let bounds = model.bounds();
    assert!(
        bounds.centre.abs_diff_eq(Vec3::new(5.0, 0.0, 0.0), 1e-3),
        "{bounds:?}"
    );
    assert!((bounds.radius - 10.0).abs() < 1e-3, "{bounds:?}");
}

#[test]
fn the_bounds_of_a_model_collapsed_to_a_point_are_that_point() {
    let mut scene = Scene::with_meshes(vec![vec![floor_prim(0.0)]]);
    scene.nodes[0].xform = Xform::Trs {
        t: [5.0, 2.0, 1.0],
        r: [0.0, 0.0, 0.0, 1.0],
        s: [0.0, 0.0, 0.0],
    };
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    let bounds = model.bounds();
    assert!(
        bounds.centre.abs_diff_eq(Vec3::new(5.0, 2.0, 1.0), 1e-3),
        "{bounds:?}"
    );
    assert!(bounds.radius < 1e-3, "{bounds:?}");
}

#[test]
fn bounds_are_the_sphere_of_level_zero() {
    let mut scene = group_scene(&["rock_lod0", "rock_lod1"]);
    scene.nodes[1].xform = Xform::translate([2.0, 0.0, 0.0]);
    scene.nodes[2].xform = Xform::translate([50.0, 0.0, 0.0]);
    let (_dir, path) = write_gltf(&scene);

    let model = load_model(&path).expect("model loads");

    let bounds = model.bounds();
    let half_diagonal = 0.75_f32.sqrt();
    assert!(
        bounds.centre.abs_diff_eq(Vec3::new(2.0, 0.0, 0.0), 1e-3),
        "{bounds:?}"
    );
    assert!((bounds.radius - half_diagonal).abs() < 1e-3, "{bounds:?}");
}

/// Three levels with different geometry: a cube (12 triangles), a quad (2) and one triangle.
fn varied_levels_path() -> (TempDir, PathBuf) {
    let one_triangle = crate::support::Prim {
        indices: Some(vec![0, 1, 2]),
        ..floor_prim(0.0)
    };
    let mut scene = group_scene(&["rock_lod0", "rock_lod1", "rock_lod2"]);
    scene.meshes = vec![vec![cube_prim()], vec![floor_prim(0.0)], vec![one_triangle]];
    write_gltf(&scene)
}

/// The physics world of the sim: a 2 m quad 0.5 m above the copy's origin, built from
/// vertices written here, not from any mesh the model draws.
fn world_with_the_copys_collider() -> PhysicsWorld {
    let collider = WorldMesh::new(
        vec![
            [0.0, 0.5, 0.0],
            [0.0, 0.5, 2.0],
            [2.0, 0.5, 2.0],
            [2.0, 0.5, 0.0],
        ],
        vec![[0.0, 1.0, 0.0]; 4],
        vec![1.0; 4],
        vec![[0.0; 3]; 4],
        vec![1.0; 4],
        vec![0; 4],
        vec![0, 1, 2, 0, 2, 3],
    )
    .expect("the collider is a valid mesh");
    let mut world = PhysicsWorld::new();
    world.set_world_mesh(WorldMeshId(0), &collider, HitTag(7));
    world.step(1.0 / 60.0);
    world
}

#[test]
fn the_hit_is_the_same_at_every_level() {
    let world = world_with_the_copys_collider();
    let (_dir, path) = varied_levels_path();
    let model = load_model(&path).expect("the model loads");
    let ray = RayQuery {
        origin: Vec3::new(1.0, 5.0, 1.0),
        direction: Vec3::NEG_Y,
        max_distance: 20.0,
        ignore: None,
    };
    let copy = Affine3A::from_translation(Vec3::new(1.0, 0.0, 1.0));

    let mut hits = Vec::new();
    let mut triangles = Vec::new();
    for level in 0..3 {
        let drawn: Vec<usize> = model
            .placements_at(copy, level)
            .map(|(mesh, _)| mesh)
            .collect();
        assert_eq!(drawn, vec![level], "level {level} draws its own mesh");
        triangles.push(model.meshes()[drawn[0]].mesh.indices().len() / 3);
        hits.push(world.cast_ray(&ray).expect("the ray reaches the collider"));
    }

    assert_eq!(triangles, vec![12, 2, 1], "the levels differ in geometry");
    assert_eq!(hits[0].tag, HitTag(7));
    assert!((hits[0].distance - 4.5).abs() < 1e-4, "{:?}", hits[0]);
    assert_eq!(hits[1], hits[0]);
    assert_eq!(hits[2], hits[0]);
}

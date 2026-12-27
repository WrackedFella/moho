use std::path::{Path, PathBuf};

use glam::{Affine3A, Vec3};
use moho_level::{LevelErrorKind, Model, load, load_model};
use moho_physics::{HitTag, PhysicsWorld, RayQuery};
use moho_render_api::WorldMeshId;
use serde_json::json;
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
    assert!((levels[1].switch_size - 0.10).abs() < 1e-6, "{levels:?}");
    assert!((levels[2].switch_size - 0.04).abs() < 1e-6, "{levels:?}");
    assert_eq!(mesh_ids(&model, 0), vec![0]);
    assert_eq!(mesh_ids(&model, 1), vec![1]);
    assert_eq!(mesh_ids(&model, 2), vec![2]);
    let at_root: Vec<usize> = model
        .placements(Affine3A::IDENTITY)
        .map(|(mesh, _)| mesh)
        .collect();
    assert_eq!(at_root, vec![0], "placements yields level 0 only");
}

#[test]
fn a_model_without_lods_loads_as_before() {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()], vec![floor_prim(0.0)]];
    scene.nodes = vec![
        Node {
            xform: Xform::translate([3.0, 0.0, 0.0]),
            ..named("cube", Some(0), Vec::new())
        },
        named("floor", Some(1), Vec::new()),
    ];
    scene.roots = vec![0, 1];
    let (_dir, path) = write_gltf(&scene);
    let root = Affine3A::from_translation(Vec3::new(0.0, 4.0, 0.0));

    let model = load_model(&path).expect("model loads");

    assert!(model.detail_levels().is_empty());
    let placed: Vec<_> = model.placements(root).collect();
    let placed_at: Vec<_> = model.placements_at(root, 0).collect();
    assert_eq!(placed.len(), 2);
    assert_eq!(placed_at, placed);
    assert!(placed[0].1.abs_diff_eq(
        root * Affine3A::from_translation(Vec3::new(3.0, 0.0, 0.0)),
        1e-5
    ));
    let bounds = model.bounds();
    assert!(
        bounds.radius >= 10.0,
        "the floor's 20 m extent is inside the bounds: {bounds:?}"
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
    assert!((levels[1].switch_size - 0.25).abs() < 1e-6, "{levels:?}");
    assert!(
        (levels[2].switch_size - 0.04).abs() < 1e-6,
        "a level without extras keeps its default: {levels:?}"
    );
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
            vec![format!("rock_lod{level}"), "moss".to_owned()],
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

fn floor_collider_path() -> (TempDir, PathBuf) {
    write_gltf(&Scene::with_meshes(vec![vec![floor_prim(0.0)]]))
}

fn world_with_floor(path: &Path) -> PhysicsWorld {
    let level = load(path).expect("the floor loads");
    let mut world = PhysicsWorld::new();
    for (id, level_mesh) in level.meshes.iter().enumerate() {
        world.set_world_mesh(WorldMeshId(id as u64), &level_mesh.mesh, HitTag(7));
    }
    world.step(1.0 / 60.0);
    world
}

#[test]
fn the_hit_is_the_same_at_every_level() {
    let (_floor_dir, floor_path) = floor_collider_path();
    let world = world_with_floor(&floor_path);
    let (_dir, model) = load_group(&["rock_lod0", "rock_lod1", "rock_lod2"]);
    let ray = RayQuery {
        origin: Vec3::new(1.0, 5.0, 1.0),
        direction: Vec3::NEG_Y,
        max_distance: 20.0,
        ignore: None,
    };
    let copy = Affine3A::from_translation(Vec3::new(1.0, 0.0, 1.0));

    let mut hits = Vec::new();
    for level in 0..3 {
        let drawn: Vec<usize> = model
            .placements_at(copy, level)
            .map(|(mesh, _)| mesh)
            .collect();
        assert_eq!(drawn, vec![level], "level {level} draws its own mesh");
        hits.push(world.cast_ray(&ray).expect("the ray reaches the floor"));
    }

    assert_eq!(hits[0].tag, HitTag(7));
    assert!((hits[0].distance - 5.0).abs() < 1e-4, "{:?}", hits[0]);
    assert_eq!(hits[1], hits[0]);
    assert_eq!(hits[2], hits[0]);
}

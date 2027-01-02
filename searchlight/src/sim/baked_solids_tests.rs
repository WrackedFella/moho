//! Baked solid pieces are world geometry: a walker stops at one, a ray hits it, agents path
//! around it, and the same baked level replays identically.
//!
//! The fixture is a 60 m floor, the player at the origin facing +Z, and one baked 2 m rock whose
//! near face is 2 m ahead (x in [-1, 1], z in [2, 4], y in [0, 2]).

use moho_core::assets::AssetRoots;
use moho_level::{
    BakeStamp, BakedPiece, BakedRule, CellCoord, Interaction, Level, LevelHash, LevelMesh,
    MeshPaint, ScatterBake,
};
use moho_physics::{CharacterCommand, RayQuery};
use tempfile::TempDir;

use super::test_fixtures::*;
use super::*;
use crate::arena::{
    ArenaError, ArenaMarkers, arena_mesh_id, baked_mesh_id, baked_solids, control_mesh_id,
    physics_world_with_solids,
};
use crate::tag::SurfaceTag;
use crate::test_support::{DT, box_mesh, level_marker, test_config};

const ROCK_FACE: f32 = 2.0;

/// Where the test rays start on Z: in front of the player's hull and short of the rock.
const RAY_START: f32 = 1.0;

/// The bytes of a glTF binary holding one node, `rock`, whose mesh is a 2 m cube from y = 0 up,
/// centred on x and z.
fn rock_glb() -> Vec<u8> {
    let corners: [[f32; 3]; 8] = [
        [-1.0, 0.0, -1.0],
        [1.0, 0.0, -1.0],
        [1.0, 2.0, -1.0],
        [-1.0, 2.0, -1.0],
        [-1.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 2.0, 1.0],
        [-1.0, 2.0, 1.0],
    ];
    let indices: [u32; 36] = [
        0, 3, 2, 0, 2, 1, 4, 5, 6, 4, 6, 7, 0, 4, 7, 0, 7, 3, 1, 2, 6, 1, 6, 5, 0, 1, 5, 0, 5, 4,
        3, 7, 6, 3, 6, 2,
    ];
    let mut bin = Vec::new();
    for corner in corners {
        for value in corner {
            bin.extend(value.to_le_bytes());
        }
    }
    for _ in corners {
        for value in [0.0_f32, 1.0, 0.0] {
            bin.extend(value.to_le_bytes());
        }
    }
    for index in indices {
        bin.extend(index.to_le_bytes());
    }
    let json = serde_json::json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": "rock", "mesh": 0 }],
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": 0, "NORMAL": 1 },
            "indices": 2,
            "mode": 4,
        }] }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 8, "type": "VEC3",
              "min": [-1.0, 0.0, -1.0], "max": [1.0, 2.0, 1.0] },
            { "bufferView": 1, "componentType": 5126, "count": 8, "type": "VEC3" },
            { "bufferView": 2, "componentType": 5125, "count": 36, "type": "SCALAR" },
        ],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 96 },
            { "buffer": 0, "byteOffset": 96, "byteLength": 96 },
            { "buffer": 0, "byteOffset": 192, "byteLength": 144 },
        ],
        "buffers": [{ "byteLength": bin.len() }],
    });
    crate::test_support::Gltf { json, bin }.pack()
}

/// A folder holding `rock.glb`, as the game's placeholder assets.
fn rock_assets() -> (TempDir, AssetRoots) {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(dir.path().join("rock.glb"), rock_glb()).expect("write the rock");
    let assets = AssetRoots::placeholders(dir.path()).expect("the folder exists");
    (dir, assets)
}

#[test]
fn the_fixture_rock_is_a_two_metre_cube_standing_on_the_floor() {
    let (dir, _assets) = rock_assets();

    let model = moho_level::load_model(&dir.path().join("rock.glb")).expect("the rock loads");

    let positions = model.meshes()[0].mesh.positions();
    let top = positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    let bottom = positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    assert_eq!((model.meshes().len(), positions.len()), (1, 8));
    assert_eq!((bottom, top), (0.0, 2.0));
}

/// The piece of rule 0: the rock at `position`, turned `yaw`, unscaled.
fn rock_at(position: Vec3, yaw: f32) -> BakedPiece {
    BakedPiece {
        rule: 0,
        piece: 0,
        cell: CellCoord {
            x: (position.x / 16.0).floor() as i32,
            z: (position.z / 16.0).floor() as i32,
        },
        position,
        yaw,
        scale: 1.0,
    }
}

/// A 60 m floor with the player spawn at the origin and a bake of one solid rule (`model`) with
/// `pieces`.
fn baked_level(model: &str, pieces: Vec<BakedPiece>) -> Level {
    Level {
        meshes: vec![LevelMesh {
            mesh: box_mesh(Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
            material: Some("floor".to_owned()),
            paint: MeshPaint::Unpainted,
        }],
        markers: vec![level_marker("player_spawn", Vec3::ZERO)],
        scatter: Some(ScatterBake {
            version: moho_level::bake::BAKE_VERSION,
            stamp: BakeStamp {
                rules: [0; 32],
                geometry: LevelHash::from_bytes([0; 32]),
            },
            seed: 0,
            rules: vec![BakedRule {
                id: "rock".into(),
                interaction: Interaction::Solid,
                models: vec![model.into()],
            }],
            pieces,
        }),
    }
}

fn rock_level() -> Level {
    baked_level("rock.glb", vec![rock_at(Vec3::new(0.0, 0.0, 3.0), 0.0)])
}

/// The arena of `level`, its baked solids loaded from `assets`.
fn arena_of(level: &Level, assets: &AssetRoots) -> Arc<Arena> {
    let markers = ArenaMarkers::from_level(level).expect("the fixture's markers are valid");
    let solids = baked_solids(level, assets).expect("the rock loads");
    Arc::new(Arena::from_level_with_solids(level, &markers, solids).expect("the level builds"))
}

/// The same arena with no solids: the rock is in the bake but nothing reads it.
fn arena_without_solids(level: &Level) -> Arc<Arena> {
    let markers = ArenaMarkers::from_level(level).expect("the fixture's markers are valid");
    Arc::new(Arena::from_level(level, &markers).expect("the level builds"))
}

fn sim_on(arena: &Arc<Arena>) -> SearchlightSim {
    SearchlightSim::with_start(
        Arc::clone(arena),
        test_config(rifle_with(30), vec![]),
        Start::Empty,
    )
}

fn forward() -> SearchlightCommand {
    moving(1.0, 0.0, None, false)
}

fn ray_along_z(world: &moho_physics::PhysicsWorld, x: f32) -> Option<moho_physics::RayHit> {
    world.cast_ray(&RayQuery {
        origin: Vec3::new(x, 1.0, RAY_START),
        direction: Vec3::Z,
        max_distance: 10.0,
        ignore: None,
    })
}

#[test]
fn a_walker_stops_at_a_baked_rock() {
    let (_dir, assets) = rock_assets();
    let level = rock_level();
    let mut walker = sim_on(&arena_of(&level, &assets));
    let mut free_walker = sim_on(&arena_without_solids(&level));

    hold(&mut walker, &forward(), 60);
    hold(&mut free_walker, &forward(), 60);

    assert!(
        free_walker.player().position.z > ROCK_FACE + 1.0,
        "with no solids the walker goes straight through, at {:?}",
        free_walker.player().position
    );
    let at = walker.player().position;
    assert!(
        at.z < ROCK_FACE,
        "the walker is inside or past the rock, at {at:?}"
    );
    assert!(
        at.z > ROCK_FACE - 1.5,
        "the walker never reached the rock, at {at:?}"
    );
}

#[test]
fn a_shot_ray_hits_the_rock() {
    let (_dir, assets) = rock_assets();
    let sim = sim_on(&arena_of(&rock_level(), &assets));

    let hit = ray_along_z(sim.world(), 0.0).expect("the ray meets the rock");
    let beside = ray_along_z(sim.world(), 3.0);

    assert!(
        (hit.distance - (ROCK_FACE - RAY_START)).abs() < 0.05,
        "the near face is 1 m from the origin of the ray, got {}",
        hit.distance
    );
    assert!(hit.normal.dot(Vec3::NEG_Z) > 0.99, "{:?}", hit.normal);
    assert_eq!(hit.tag, SurfaceTag::World.into());
    assert!(beside.is_none(), "a ray beside the rock hits {beside:?}");
}

#[test]
fn the_free_physics_world_holds_the_rock_too() {
    let (_dir, assets) = rock_assets();
    let level = rock_level();
    let solids = baked_solids(&level, &assets).expect("the rock loads");

    let with = physics_world_with_solids(&level, &solids);
    let hit = ray_along_z(&with, 0.0).expect("the ray meets the rock");

    assert!((hit.distance - (ROCK_FACE - RAY_START)).abs() < 0.05);
    assert_eq!(hit.tag, SurfaceTag::World.into());
    assert!(
        ray_along_z(&crate::arena::physics_world(&level), 0.0).is_none(),
        "the plain level world has no rock"
    );
}

/// Whether the XZ projection of the segment `a`-`b` touches the box `[min, max]`.
fn segment_touches(a: Vec3, b: Vec3, min: [f32; 2], max: [f32; 2]) -> bool {
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    let from = [a.x, a.z];
    let delta = [b.x - a.x, b.z - a.z];
    for axis in 0..2 {
        if delta[axis].abs() < f32::EPSILON {
            if from[axis] < min[axis] || from[axis] > max[axis] {
                return false;
            }
            continue;
        }
        let t0 = (min[axis] - from[axis]) / delta[axis];
        let t1 = (max[axis] - from[axis]) / delta[axis];
        enter = enter.max(t0.min(t1));
        leave = leave.min(t0.max(t1));
    }
    enter <= leave
}

#[test]
fn the_arena_navmesh_goes_around_the_rock() {
    let (_dir, assets) = rock_assets();
    let level = rock_level();
    let (from, to) = (Vec3::new(0.0, 0.0, -6.0), Vec3::new(0.0, 0.0, 12.0));
    let open = arena_without_solids(&level)
        .nav
        .path(from, to)
        .expect("the open floor is walkable");
    assert_eq!(open.len(), 2, "with no rock the path is straight");

    let path = arena_of(&level, &assets)
        .nav
        .path(from, to)
        .expect("a way round the rock exists");

    assert!(path.len() > 2, "the path bends: {path:?}");
    for pair in path.windows(2) {
        assert!(
            !segment_touches(pair[0], pair[1], [-1.0, 2.0], [1.0, 4.0]),
            "{:?} to {:?} crosses the rock",
            pair[0],
            pair[1]
        );
    }
}

#[test]
fn a_missing_piece_model_is_an_error_naming_it() {
    let empty = tempfile::tempdir().expect("temp folder");
    let assets = AssetRoots::placeholders(empty.path()).expect("the folder exists");
    let level = baked_level(
        "boulders/gone.glb",
        vec![rock_at(Vec3::new(0.0, 0.0, 3.0), 0.0)],
    );

    let error = baked_solids(&level, &assets).expect_err("the model is not there");

    match &error {
        ArenaError::BakedPiece { model, .. } => assert_eq!(model, "boulders/gone.glb"),
        other => panic!("expected a baked piece error, got {other:?}"),
    }
    assert!(error.to_string().contains("boulders/gone.glb"), "{error}");
}

#[test]
fn an_unreadable_piece_model_is_an_error_naming_it() {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(dir.path().join("rock.glb"), b"not a glb").expect("write junk");
    let assets = AssetRoots::placeholders(dir.path()).expect("the folder exists");

    let error = baked_solids(&rock_level(), &assets).expect_err("the model is junk");

    match &error {
        ArenaError::BakedPiece { model, .. } => assert_eq!(model, "rock.glb"),
        other => panic!("expected a baked piece error, got {other:?}"),
    }
}

#[test]
fn baked_mesh_ids_are_distinct_and_clear_of_the_other_bases() {
    let baked: Vec<_> = (0..2_000).map(baked_mesh_id).collect();

    for (index, id) in baked.iter().enumerate() {
        assert!(!baked[..index].contains(id), "{id:?} repeats");
        assert_ne!(*id, arena_mesh_id(index));
        assert_ne!(*id, control_mesh_id(index));
    }
    assert!(baked.iter().all(|id| id.0 >= 1 << 33), "{:?}", baked[0]);
}

/// Ticks of the replay run.
const REPLAY_TICKS: usize = 600;

/// Walking into the rock, jumping now and then and firing on a steady beat.
fn scripted(tick: usize) -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            jump: tick.is_multiple_of(97),
            ..CharacterCommand::default()
        },
        fire: tick % 45 == 1,
        ..SearchlightCommand::default()
    }
}

#[test]
fn baked_solids_replay_identically() {
    let (_dir, assets) = rock_assets();
    let arena = arena_of(&rock_level(), &assets);
    let mut first = sim_on(&arena);
    let mut second = sim_on(&arena);

    for tick in 0..REPLAY_TICKS {
        let command = scripted(tick);
        first.tick(&command, DT);
        second.tick(&command, DT);

        assert_eq!(
            first.player(),
            second.player(),
            "player state differs at tick {tick}"
        );
        assert_eq!(
            first.pending_feedback(),
            second.pending_feedback(),
            "feedback differs at tick {tick}"
        );
        assert!(
            first.player().position.z < ROCK_FACE,
            "the player is past the rock at tick {tick}, at {:?}",
            first.player().position
        );
        first.drain_feedback();
        second.drain_feedback();
    }
}

#[test]
fn a_rock_placed_off_the_origin_cell_and_turned_still_blocks() {
    let (_dir, assets) = rock_assets();
    let turned = std::f32::consts::FRAC_PI_4;
    let level = baked_level("rock.glb", vec![rock_at(Vec3::new(20.0, 0.0, 3.0), turned)]);
    let arena = arena_of(&level, &assets);

    let sim = sim_on(&arena);
    let head_on = sim.world().cast_ray(&RayQuery {
        origin: Vec3::new(20.0, 1.0, -2.0),
        direction: Vec3::Z,
        max_distance: 10.0,
        ignore: None,
    });

    let hit = head_on.expect("the turned rock in another cell is there");
    let corner = std::f32::consts::SQRT_2;
    assert!(
        (hit.distance - (5.0 - corner)).abs() < 0.05,
        "a rock turned 45 degrees presents its corner, got {}",
        hit.distance
    );
    assert_eq!(arena.baked_solids.len(), 1);
    assert_eq!(arena.baked_solids[0].0, CellCoord { x: 1, z: 0 });
}

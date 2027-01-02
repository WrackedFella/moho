//! Baked solid pieces are world geometry: a walker stops at one, a ray hits it, agents path
//! around it, and the same baked level replays identically.
//!
//! The fixture is a 60 m floor, the player at the origin facing +Z, and one baked 2 m rock whose
//! near face is 2 m ahead (x in [-1, 1], z in [2, 4], y in [0, 2]).

use std::collections::HashSet;

use moho_core::assets::AssetRoots;
use moho_level::{BakedPiece, CellCoord, Level, LevelMesh, MeshPaint};
use moho_physics::{CharacterCommand, RayQuery};
use moho_render_api::WorldMeshId;

use super::test_fixtures::*;
use super::*;
use crate::arena::{
    ArenaError, ArenaMarkers, arena_mesh_id, baked_mesh_id, baked_solids, control_mesh_id,
    physics_world_with_solids,
};
use crate::game::SCATTER_MESH_BASE;
use crate::tag::SurfaceTag;
use crate::test_support::{DT, box_mesh, level_marker, rock_assets, solid_bake, test_config};

const ROCK_FACE: f32 = 2.0;

/// Where the test rays start on Z: in front of the player's hull and short of the rock.
const RAY_START: f32 = 1.0;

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
        scatter: Some(solid_bake(&[model], pieces)),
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

    let world = physics_world_with_solids(&level, &solids);
    let hit = ray_along_z(&world, 0.0).expect("the ray meets the rock");

    assert!((hit.distance - (ROCK_FACE - RAY_START)).abs() < 0.05);
    assert_eq!(hit.tag, SurfaceTag::World.into());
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
fn a_piece_of_a_rule_the_bake_lacks_is_an_error() {
    let (_dir, assets) = rock_assets();
    let mut piece = rock_at(Vec3::new(0.0, 0.0, 3.0), 0.0);
    piece.rule = 7;
    let level = baked_level("rock.glb", vec![piece]);

    let error = baked_solids(&level, &assets).expect_err("rule 7 does not exist");

    match &error {
        ArenaError::BakedPiece { model, reason } => {
            assert_eq!(model, "rule[7]");
            assert_eq!(reason, "no such rule");
        }
        other => panic!("expected a baked piece error, got {other:?}"),
    }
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
    const COUNT: usize = 5_000;
    // The dummy, held-model and scatter bases are private to the game's staging; their values are
    // the ones it assigns.
    let others: [fn(usize) -> WorldMeshId; 6] = [
        arena_mesh_id,
        control_mesh_id,
        |i| WorldMeshId((1 << 32) + i as u64),
        |i| WorldMeshId((5 << 32) + i as u64),
        |i| WorldMeshId(SCATTER_MESH_BASE + i as u64),
        baked_mesh_id,
    ];

    let all: HashSet<WorldMeshId> = others
        .iter()
        .flat_map(|id_of| (0..COUNT).map(id_of))
        .collect();

    assert_eq!(all.len(), others.len() * COUNT, "some ids collide");
}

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
    let level = rock_level();
    let mut first = sim_on(&arena_of(&level, &assets));
    let mut second = sim_on(&arena_of(&level, &assets));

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
fn rocks_in_two_cells_both_stop_a_ray() {
    let (_dir, assets) = rock_assets();
    let level = baked_level(
        "rock.glb",
        vec![
            rock_at(Vec3::new(0.0, 0.0, 3.0), 0.0),
            rock_at(Vec3::new(20.0, 0.0, 3.0), 0.0),
        ],
    );
    let arena = arena_of(&level, &assets);
    let sim = sim_on(&arena);

    for x in [0.0, 20.0] {
        let hit = ray_along_z(sim.world(), x)
            .unwrap_or_else(|| panic!("the ray at x = {x} meets no rock"));

        assert!(
            (hit.distance - (ROCK_FACE - RAY_START)).abs() < 0.05,
            "x = {x}: got {}",
            hit.distance
        );
    }
    let cells: Vec<CellCoord> = arena.baked_solids.iter().map(|(cell, _)| *cell).collect();
    assert_eq!(cells, [CellCoord { x: 0, z: 0 }, CellCoord { x: 1, z: 0 }]);
}

/// A folder holding `rock.glb` with the given bytes.
fn assets_with_rock(bytes: &[u8]) -> (tempfile::TempDir, AssetRoots) {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(dir.path().join("rock.glb"), bytes).expect("write the rock");
    let assets = AssetRoots::placeholders(dir.path()).expect("the folder exists");
    (dir, assets)
}

/// Asserts the floor is still there at the rock's place and beside it, and that the player can
/// still walk where the rock was placed.
fn assert_floor_only(arena: &Arc<Arena>, what: &str) {
    let sim = sim_on(arena);
    for x in [0.0, 3.0] {
        let hit = sim
            .world()
            .cast_ray(&RayQuery {
                origin: Vec3::new(x, 1.0, 3.0),
                direction: Vec3::NEG_Y,
                max_distance: 5.0,
                ignore: None,
            })
            .unwrap_or_else(|| panic!("{what}: no floor below x = {x}"));
        assert!(
            (hit.distance - 1.0).abs() < 0.05,
            "{what}: {}",
            hit.distance
        );
    }
    assert!(
        arena
            .nav
            .path(Vec3::new(-6.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 0.0))
            .is_some(),
        "{what}: the floor lost its navmesh"
    );
}

#[test]
fn a_solid_piece_whose_model_has_no_vertices_leaves_the_floor_alone() {
    let (_dir, assets) = assets_with_rock(&crate::test_support::empty_glb());
    let level = rock_level();

    let arena = arena_of(&level, &assets);
    let mut walker = sim_on(&arena);
    hold(&mut walker, &forward(), 90);

    assert_floor_only(&arena, "empty model");
    assert!(
        walker.player().position.z > ROCK_FACE + 1.0,
        "nothing stands where the empty piece is, at {:?}",
        walker.player().position
    );
    let world = physics_world_with_solids(&level, &arena.baked_solids);
    assert!(ray_along_z(&world, 0.0).is_none());
}

#[test]
fn degenerate_collision_leaves_the_floor_alone() {
    let flat = crate::test_support::box_glb("rock", Vec3::ZERO, Vec3::ZERO, &[]);
    let cases = [
        ("a zero-size model", flat, 1.0),
        ("a zero-scale piece", crate::test_support::rock_glb(), 0.0),
    ];
    for (what, glb, scale) in cases {
        let (_dir, assets) = assets_with_rock(&glb);
        let mut piece = rock_at(Vec3::new(0.0, 0.0, 3.0), 0.0);
        piece.scale = scale;
        let level = baked_level("rock.glb", vec![piece]);

        let arena = arena_of(&level, &assets);

        assert_floor_only(&arena, what);
        let world = physics_world_with_solids(&level, &arena.baked_solids);
        assert!(ray_along_z(&world, 0.0).is_none(), "{what}");
    }
}

#[test]
fn a_rocks_side_face_returns_its_own_normal() {
    let (_dir, assets) = rock_assets();
    let level = baked_level("rock.glb", vec![rock_at(Vec3::new(0.0, 0.0, 3.0), 0.0)]);
    let sim = sim_on(&arena_of(&level, &assets));
    let from_the_east = |origin: Vec3, direction: Vec3| {
        sim.world().cast_ray(&RayQuery {
            origin,
            direction,
            max_distance: 10.0,
            ignore: None,
        })
    };

    let east = from_the_east(Vec3::new(5.0, 1.0, 3.0), Vec3::NEG_X).expect("hits the east face");
    let top = from_the_east(Vec3::new(0.0, 5.0, 3.0), Vec3::NEG_Y).expect("hits the top");

    assert!(east.normal.dot(Vec3::X) > 0.99, "{:?}", east.normal);
    assert!(top.normal.dot(Vec3::Y) > 0.99, "{:?}", top.normal);
    assert!((top.distance - 3.0).abs() < 0.05, "{}", top.distance);
}

#[test]
fn a_walker_sliding_along_a_rock_stays_out_of_it() {
    let (_dir, assets) = rock_assets();
    let level = baked_level("rock.glb", vec![rock_at(Vec3::new(-2.0, 0.0, 3.0), 0.0)]);
    let mut walker = sim_on(&arena_of(&level, &assets));
    // Right of a player facing +Z is -X.
    let diagonal = moving(1.0, 1.0, None, false);

    for tick in 0..60 {
        walker.tick(&diagonal, DT);

        let at = walker.player().position;
        let inside = at.x > -3.0 && at.x < -1.0 && at.z > 2.0 && at.z < 4.0;
        assert!(
            !inside,
            "tick {tick}: the walker is inside the rock at {at:?}"
        );
    }

    assert!(
        walker.player().position.x < -1.0,
        "the walker never reached the rock, at {:?}",
        walker.player().position
    );
}
